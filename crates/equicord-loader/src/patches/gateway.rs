// Phoenix's gateway session hands every inflated inbound frame to one function
// (`frame_handler`), and sends outbound frames through `SendQueue::push_foreground`
// (for client commands) and `encode_outbound_message` (for all frames including
// IDENTIFY/HEARTBEAT/RESUME).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Decoder, DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};

use super::locate::read_vtable_fn;
use crate::api::gateway::{self, OutboundVerdict};
use crate::log;
use crate::utils::arguments::{self, Abi};
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

type Handle = extern "C-unwind" fn(*mut u8, *mut u8, *const [usize; 2], u64, u8, *mut u8) -> *mut u8;
type PushFg = extern "C-unwind" fn(*mut u8, *mut [usize; 3]);
type EventsPush = extern "C-unwind" fn(*mut u8, *const [usize; 9]);
#[cfg(not(target_arch = "aarch64"))]
type EncodeOutbound = extern "C-unwind" fn(*mut u8, *const u8, *mut [usize; 3]) -> *mut u8;
type PhoenixAlloc = extern "C" fn(usize, usize) -> *mut u8;
type PhoenixDropString = extern "C-unwind" fn(*mut [usize; 3]);

const ARGUMENTS: usize = 6;
const ACTION_SEND_TAG: usize = 2;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static ETF_SEEN: AtomicBool = AtomicBool::new(false);

static OUT_PUSH_TRAMP: AtomicUsize = AtomicUsize::new(0);
static OUT_ENCODE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static EVENTS_PUSH: AtomicUsize = AtomicUsize::new(0);
static PHOENIX_ALLOC: AtomicUsize = AtomicUsize::new(0);
static PHOENIX_DROP_STRING: AtomicUsize = AtomicUsize::new(0);

// Phoenix panics may unwind through here.
extern "C-unwind" fn detour(
    out: *mut u8,
    session: *mut u8,
    frame: *const [usize; 2],
    now: u64,
    compressed: u8,
    events: *mut u8,
) -> *mut u8 {
    // SAFETY: installed while the process is still starting, before any session exists.
    let original: Handle = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    // SAFETY: both frame forms stay valid until the original returns.
    let bytes = unsafe {
        let [ptr, len] = *frame;
        let (ptr, len) = if ptr == 0 {
            let [_, ptr, len] = *(len as *const [usize; 3]);
            (ptr, len)
        } else {
            (ptr, len)
        };
        if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(ptr as *const u8, len)
        }
    };
    if bytes.first() == Some(&0x83) && !ETF_SEEN.swap(true, Ordering::Relaxed) {
        log("gateway: this session uses ETF, plugins will not see its events");
    }
    let Some(dispatch) = catch_unwind(|| gateway::inbound(bytes)).ok().flatten() else {
        let result = original(out, session, frame, now, compressed, events);
        unsafe { drain_into_events(events) };
        return result;
    };
    let result = match &dispatch.frame {
        Some(bytes) => {
            let frame = [bytes.as_ptr() as usize, bytes.len()];
            original(out, session, &frame, now, compressed, events)
        }
        None => original(out, session, frame, now, compressed, events),
    };
    unsafe { drain_into_events(events) };
    let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
    result
}

// Allocates a Phoenix-owned `String` (`[cap, ptr, len]`) using Phoenix's global allocator.
// SAFETY: `PHOENIX_ALLOC` must be initialized to Phoenix's `__rust_alloc(size, align)`.
unsafe fn alloc_phoenix_string(text: &str) -> Option<[usize; 3]> {
    let alloc_addr = PHOENIX_ALLOC.load(Ordering::Acquire);
    if alloc_addr == 0 || text.is_empty() {
        return None;
    }
    let alloc: PhoenixAlloc = std::mem::transmute(alloc_addr);
    let ptr = alloc(text.len(), 1);
    if ptr.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len());
    Some([text.len(), ptr as usize, text.len()])
}

// Injects any queued `equicord.gateway.send()` frames onto `frame_handler`'s `events` vec
// as `SessionAction::Send(String)` so `transport::run` transmits them immediately.
// SAFETY: `events` must be the live `&mut Vec<SessionAction>` passed to `frame_handler`.
unsafe fn drain_into_events(events: *mut u8) {
    if events.is_null() || !gateway::has_queued_sends() {
        return;
    }
    let push_addr = EVENTS_PUSH.load(Ordering::Acquire);
    if push_addr == 0 {
        return;
    }
    let push: EventsPush = std::mem::transmute(push_addr);
    for wire in gateway::drain_queued_sends() {
        if let Some([cap, ptr, len]) = alloc_phoenix_string(&wire) {
            let action = [ACTION_SEND_TAG, cap, ptr, len, 0, 0, 0, 0, 0];
            push(events, &action);
        }
    }
}

// Injects any queued `equicord.gateway.send()` frames directly into `SendQueue::push_foreground`.
// SAFETY: `queue` must be a live `&mut SendQueue` on the gateway transport task.
unsafe fn drain_into_push_fg(queue: *mut u8, original: PushFg) {
    if queue.is_null() || !gateway::has_queued_sends() {
        return;
    }
    for wire in gateway::drain_queued_sends() {
        if let Some(mut raw) = alloc_phoenix_string(&wire) {
            original(queue, &mut raw);
        }
    }
}

// SAFETY: `text` must point to a valid Phoenix Rust `String` laid out as `[cap, ptr, len]`.
unsafe fn phoenix_string_bytes<'a>(text: *const [usize; 3]) -> &'a [u8] {
    let [_, ptr, len] = *text;
    if ptr == 0 || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr as *const u8, len)
    }
}

// Replaces `*text` with a fresh Phoenix-allocated `String` containing `next` and drops
// the old Phoenix `String` with Phoenix's own destructor.
// SAFETY: `text` must point to a valid Phoenix `String`; alloc/drop must be initialized.
unsafe fn replace_phoenix_string(text: *mut [usize; 3], next: &str) {
    let alloc_addr = PHOENIX_ALLOC.load(Ordering::Acquire);
    let drop_addr = PHOENIX_DROP_STRING.load(Ordering::Acquire);
    if alloc_addr == 0 || drop_addr == 0 || next.is_empty() {
        return;
    }
    let alloc: PhoenixAlloc = std::mem::transmute(alloc_addr);
    let drop_string: PhoenixDropString = std::mem::transmute(drop_addr);
    let ptr = alloc(next.len(), 1);
    if ptr.is_null() {
        return;
    }
    std::ptr::copy_nonoverlapping(next.as_ptr(), ptr, next.len());
    drop_string(text);
    *text = [next.len(), ptr as usize, next.len()];
}

extern "C-unwind" fn push_fg_detour(queue: *mut u8, text: *mut [usize; 3]) {
    // SAFETY: installed before any gateway session runs.
    let original: PushFg = unsafe { std::mem::transmute(OUT_PUSH_TRAMP.load(Ordering::Acquire)) };
    if !gateway::has_outbound_listeners() {
        original(queue, text);
        unsafe { drain_into_push_fg(queue, original) };
        return;
    }
    // SAFETY: `text` is a valid Phoenix `String` being pushed into `SendQueue`.
    let bytes = unsafe { phoenix_string_bytes(text) };
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes)).ok().flatten() else {
        original(queue, text);
        unsafe { drain_into_push_fg(queue, original) };
        return;
    };
    match &dispatch.verdict {
        OutboundVerdict::Drop => {
            log("gateway: a plugin dropped an outbound command");
            let drop_addr = PHOENIX_DROP_STRING.load(Ordering::Acquire);
            if drop_addr != 0 {
                // SAFETY: caller transferred ownership of `text` to `push_foreground`.
                let drop_string: PhoenixDropString = unsafe { std::mem::transmute(drop_addr) };
                drop_string(text);
                unsafe { drain_into_push_fg(queue, original) };
                return;
            }
            original(queue, text);
        }
        OutboundVerdict::Replace(next) => {
            // SAFETY: replaces `*text` using Phoenix's allocator and destructor.
            unsafe { replace_phoenix_string(text, next) };
            original(queue, text);
            let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
        }
        OutboundVerdict::Pass => {
            original(queue, text);
            let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
        }
    }
    unsafe { drain_into_push_fg(queue, original) };
}

fn should_intercept_at_encode(bytes: &[u8]) -> bool {
    // Foreground commands already ran through `push_fg_detour`; intercept protocol frames
    // (HEARTBEAT=1, IDENTIFY=2, PRESENCE_UPDATE=3, RESUME=6) and background queue commands (30, 38) here.
    // Without that hook every frame is intercepted here.
    OUT_PUSH_TRAMP.load(Ordering::Acquire) == 0 || matches!(gateway::outbound_op(bytes), Some(1 | 2 | 3 | 6 | 30 | 38))
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_gateway_encode_entry",
    "_eq_gateway_encode_entry:",
    "mov x2, x8",
    "b _eq_gateway_encode_detour",
);

#[cfg(target_arch = "aarch64")]
extern "C-unwind" {
    fn eq_gateway_encode_entry();
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C-unwind" fn eq_gateway_encode_detour(
    session: *const u8,
    text: *mut [usize; 3],
    out: *mut u8,
) -> arm64::Pair {
    let tramp = OUT_ENCODE_TRAMP.load(Ordering::Acquire);
    let call = || unsafe { arm64::call_sret(tramp, out, [session as usize, text as usize, 0, 0, 0, 0, 0, 0]) };
    if !gateway::has_outbound_listeners() {
        return call();
    }
    // SAFETY: `text` is a valid Phoenix `String`.
    let bytes = unsafe { phoenix_string_bytes(text) };
    if !should_intercept_at_encode(bytes) {
        return call();
    }
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes)).ok().flatten() else {
        return call();
    };
    if let OutboundVerdict::Replace(next) = &dispatch.verdict {
        // SAFETY: replaces `*text` using Phoenix's allocator and destructor.
        unsafe { replace_phoenix_string(text, next) };
    }
    let res = call();
    let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
    res
}

#[cfg(not(target_arch = "aarch64"))]
extern "C-unwind" fn encode_detour(out: *mut u8, session: *const u8, text: *mut [usize; 3]) -> *mut u8 {
    // SAFETY: installed before any gateway session runs.
    let original: EncodeOutbound = unsafe { std::mem::transmute(OUT_ENCODE_TRAMP.load(Ordering::Acquire)) };
    if !gateway::has_outbound_listeners() {
        return original(out, session, text);
    }
    // SAFETY: `text` is a valid Phoenix `String`.
    let bytes = unsafe { phoenix_string_bytes(text) };
    if !should_intercept_at_encode(bytes) {
        return original(out, session, text);
    }
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes)).ok().flatten() else {
        return original(out, session, text);
    };
    if let OutboundVerdict::Replace(next) = &dispatch.verdict {
        // SAFETY: replaces `*text` using Phoenix's allocator and destructor.
        unsafe { replace_phoenix_string(text, next) };
    }
    let res = original(out, session, text);
    let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
    res
}

fn frame(image: &Image) -> Result<usize, String> {
    let mut inflate: Vec<(usize, usize)> = image
        .find(b"gateway: zstd-stream failed; reconnecting with zlib-stream")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    inflate.dedup();
    let [(start, end)] = inflate[..] else {
        return Err(format!("gateway: inflate fn not unique ({} matches)", inflate.len()));
    };
    // Of the inflate fn's callees only the frame handler inlines serde_json's serializer.
    let serializers = image.column_refs(b"ser.rs", 42);
    let mut found: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .filter_map(|(_, target)| image.function_bounds(target).filter(|&(from, _)| from == target))
        .filter(|&(from, to)| serializers.iter().any(|site| (from..to).contains(site)))
        .map(|(from, _)| from)
        .collect();
    found.sort_unstable();
    found.dedup();
    let [target] = found[..] else {
        return Err(format!("gateway: frame handler not unique ({} matches)", found.len()));
    };
    arguments::forwards(image, target, ARGUMENTS).map_err(|refusal| refusal.describe("gateway: frame handler"))?;
    Ok(target)
}

#[derive(Debug, PartialEq)]
struct Outbound {
    encode: usize,
    push_fg: Option<usize>,
    events_push: usize,
    alloc: usize,
    drop_string: usize,
}

fn call_target(image: &Image, ins: &Instruction) -> Option<usize> {
    match ins.op0_kind() {
        OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
        OpKind::Memory if ins.is_ip_rel_memory_operand() => read_vtable_fn(image, ins.ip_rel_memory_address() as usize),
        _ => None,
    }
}

// Every call in `ranges` in order, and whether its first argument still holds the caller's argument `arg`.
fn x86_calls(image: &Image, ranges: &[(usize, usize)], arg: usize) -> Vec<(usize, bool)> {
    let (args, preserved): (&[Register], &[Register]) = match arguments::abi(image) {
        Ok(Abi::Win64) => (
            &[Register::RCX, Register::RDX, Register::R8, Register::R9],
            &[
                Register::RBX,
                Register::RBP,
                Register::RSI,
                Register::RDI,
                Register::R12,
                Register::R13,
                Register::R14,
                Register::R15,
            ],
        ),
        _ => (
            &[
                Register::RDI,
                Register::RSI,
                Register::RDX,
                Register::RCX,
                Register::R8,
                Register::R9,
            ],
            &[
                Register::RBX,
                Register::RBP,
                Register::R12,
                Register::R13,
                Register::R14,
                Register::R15,
            ],
        ),
    };
    let mut info = InstructionInfoFactory::new();
    let (mut held, mut slots, mut out) = (vec![args[arg]], Vec::new(), Vec::new());
    for &(from, to) in ranges {
        let Some(bytes) = image.read(from, to - from) else {
            continue;
        };
        for ins in Decoder::with_ip(64, bytes, from as u64, DecoderOptions::NONE) {
            match ins.mnemonic() {
                Mnemonic::Call => {
                    if let Some(target) = call_target(image, &ins) {
                        out.push((target, held.contains(&args[0])));
                    }
                    held.retain(|reg| preserved.contains(reg));
                    continue;
                }
                // Epilogue pops would hide the argument from landing pads placed after the return.
                Mnemonic::Pop => continue,
                _ => {}
            }
            let copied = ins.mnemonic() == Mnemonic::Mov
                && match ins.op1_kind() {
                    OpKind::Register => held.contains(&ins.op1_register()),
                    OpKind::Memory => {
                        ins.memory_index() == Register::None
                            && slots.contains(&(ins.memory_base(), ins.memory_displacement64()))
                    }
                    _ => false,
                };
            if ins.mnemonic() == Mnemonic::Mov && ins.op0_kind() == OpKind::Memory {
                let slot = (ins.memory_base(), ins.memory_displacement64());
                slots.retain(|&other| other != slot);
                if copied {
                    slots.push(slot);
                }
                continue;
            }
            for used in info.info(&ins).used_registers() {
                if matches!(
                    used.access(),
                    OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
                ) {
                    held.retain(|&reg| reg != used.register().full_register());
                }
            }
            if copied && ins.op0_register().is_gpr64() {
                held.push(ins.op0_register());
            }
        }
    }
    out
}

fn locate_alloc_in_encode_wire(image: &Image, (start, end): (usize, usize)) -> Result<usize, String> {
    let bytes = image.read(start, end - start).ok_or("gateway: encode_wire unreadable")?;
    if image.arm64 {
        let insns: Vec<(usize, Ins)> = bytes
            .chunks_exact(4)
            .enumerate()
            .map(|(i, chunk)| {
                let at = start + i * 4;
                (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
            })
            .collect();
        let mut found = Vec::new();
        for (i, &(_, ins)) in insns.iter().enumerate() {
            let Ins::Bl(target) = ins else { continue };
            if (start..end).contains(&target) {
                continue;
            }
            let before = &insns[i.saturating_sub(4)..i];
            let after = &insns[i + 1..insns.len().min(i + 8)];
            let sets_one_one = before.iter().any(|&(_, w)| matches!(w, Ins::Mov { rd: 0, imm: 1 }))
                && before.iter().any(|&(_, w)| matches!(w, Ins::Mov { rd: 1, imm: 1 }));
            let writes_etf = after.iter().any(|&(_, w)| matches!(w, Ins::Mov { imm: 0x83, .. }));
            if sets_one_one && writes_etf {
                found.push(target);
            }
        }
        found.sort_unstable();
        found.dedup();
        let [alloc] = found[..] else {
            return Err(format!("gateway: alloc not unique ({} matches)", found.len()));
        };
        return Ok(alloc);
    }
    if !image.arm64 {
        let code: Vec<_> = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        let mut found = Vec::new();
        for (i, ins) in code.iter().enumerate() {
            if ins.mnemonic() != Mnemonic::Call {
                continue;
            }
            let Some(target) = call_target(image, ins) else {
                continue;
            };
            if (start..end).contains(&target) {
                continue;
            }
            let after = &code[i + 1..code.len().min(i + 10)];
            let writes_etf = after.iter().take_while(|w| w.mnemonic() != Mnemonic::Call).any(|w| {
                w.mnemonic() == Mnemonic::Mov
                    && matches!(w.op1_kind(), OpKind::Immediate8 | OpKind::Immediate32)
                    && (w.immediate8() == 0x83 || w.immediate32() == 0x83)
            });
            if writes_etf {
                found.push(target);
            }
        }
        found.sort_unstable();
        found.dedup();
        let [alloc] = found[..] else {
            return Err(format!("gateway: alloc not unique ({} matches)", found.len()));
        };
        return Ok(alloc);
    }
    Err("gateway: alloc locator unsupported for image arch".to_owned())
}

fn locate_outbound(image: &Image, fh_start: usize) -> Result<Outbound, String> {
    // 1. "<token>" -> log_outbound_frame -> unique caller encode_outbound_message.
    let mut loggers: Vec<(usize, usize)> = image
        .find(b"<token>")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    loggers.sort_unstable();
    loggers.dedup();
    let [(log_start, log_end)] = loggers[..] else {
        return Err(format!(
            "gateway: outbound logger not unique ({} matches)",
            loggers.len()
        ));
    };
    // Linux inlines the logger into the encoder, which the transport calls from many sites.
    let (enc_start, enc_end) = match image.callers(log_start)[..] {
        [] => return Err("gateway: outbound logger has no callers".to_owned()),
        [site] => image
            .function_bounds(site)
            .ok_or("gateway: outbound encoder bounds missing")?,
        _ => (log_start, log_end),
    };
    let enc_calls: Vec<(usize, bool)> = if image.arm64 {
        image
            .calls_in(enc_start, enc_end)
            .into_iter()
            .map(|(_, target)| (target, false))
            .filter(|(target, _)| !(enc_start..enc_end).contains(target))
            .collect()
    } else {
        // Windows keeps the encoder's unwind cleanup in funclets right after it.
        let mut ranges = vec![(enc_start, enc_end)];
        while let Some(funclet) = ranges
            .last()
            .and_then(|&(_, end)| (end..end + 16).find_map(|at| image.function_bounds(at)))
            .filter(|&(from, _)| {
                image.read(from, 16).is_some_and(|bytes| {
                    let first = Decoder::with_ip(64, bytes, from as u64, DecoderOptions::NONE).decode();
                    first.memory_base() == Register::RSP && first.op1_register() == Register::RDX
                })
            })
        {
            ranges.push(funclet);
        }
        x86_calls(image, &ranges, 2)
    };
    let (wire_pos, alloc) = enc_calls
        .iter()
        .enumerate()
        .find_map(|(i, &(target, _))| {
            let bounds = image.function_bounds(target).filter(|&(from, _)| from == target)?;
            locate_alloc_in_encode_wire(image, bounds).ok().map(|alloc| (i, alloc))
        })
        .ok_or("gateway: encode_wire callee missing")?;
    let drop_string = if image.arm64 {
        enc_calls.get(wire_pos + 1).map(|&(target, _)| target)
    } else {
        let mut drops: Vec<usize> = enc_calls
            .iter()
            .filter(|&&(_, text)| text)
            .map(|&(target, _)| target)
            .collect();
        drops.sort_unstable();
        drops.dedup();
        (drops.len() == 1).then(|| drops[0])
    }
    .ok_or("gateway: drop_string callee missing")?;

    // 2. "gateway: background request dropped" -> push_command -> push_foreground.
    let mut cmd_fns: Vec<(usize, usize)> = image
        .find(b"gateway: background request dropped")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    cmd_fns.sort_unstable();
    cmd_fns.dedup();
    let [(cmd_start, cmd_end)] = cmd_fns[..] else {
        return Err(format!(
            "gateway: push_command not unique ({} matches)",
            cmd_fns.len()
        ));
    };
    // Windows queues typed commands, so there is no string push to hook there.
    let push_fg = if image.arm64 {
        let cmd_calls: Vec<usize> = image
            .calls_in(cmd_start, cmd_end)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| !(cmd_start..cmd_end).contains(target))
            .collect();
        (cmd_calls.len() >= 3 && cmd_calls[0] == cmd_calls[2]).then(|| cmd_calls[1])
    } else {
        let cmd_calls = x86_calls(image, &[(cmd_start, cmd_end)], 0);
        cmd_calls
            .windows(2)
            .find(|pair| pair[1].1 && cmd_calls.first().is_some_and(|first| first.0 == pair[0].0))
            .map(|pair| pair[1].0)
    };

    // 3. Inside frame_handler, `build_identify` (unique callee loading `{"op":`) is
    // immediately followed by `Vec<SessionAction>::push(events, &action)`.
    let (_, fh_end) = image
        .function_bounds(fh_start)
        .ok_or("gateway: frame handler bounds missing")?;
    let mut identify_fns: Vec<usize> = image
        .find(b"{\"op\":")
        .into_iter()
        .flat_map(|at| {
            // Rust fmt::Arguments compressed template may start 1 byte earlier (`\x06{"op":`).
            let mut refs = image.lea_refs(at);
            if at > 0 {
                refs.extend(image.lea_refs(at - 1));
            }
            refs
        })
        .filter_map(|lea| image.function_start(lea))
        .collect();
    identify_fns.sort_unstable();
    identify_fns.dedup();
    let fh_calls: Vec<usize> = image
        .calls_in(fh_start, fh_end)
        .into_iter()
        .map(|(_, target)| target)
        .filter(|target| !(fh_start..fh_end).contains(target))
        .collect();
    let id_pos = fh_calls
        .iter()
        .position(|t| identify_fns.contains(t))
        .ok_or("gateway: build_identify call missing in frame_handler")?;
    let events_push = *fh_calls
        .get(id_pos + 1)
        .ok_or("gateway: events_push callee missing after build_identify")?;

    Ok(Outbound {
        encode: enc_start,
        push_fg,
        events_push,
        alloc,
        drop_string,
    })
}

pub fn install(image: &Image) -> String {
    let target = match frame(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // Locate outbound targets before patching `target`, while all code bytes are untouched.
    let outbound = locate_outbound(image, target);
    // SAFETY: target starts the frame handler and the detour matches its ABI.
    let inbound_status = match unsafe { Hook::install(target, detour as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => format!("gateway: hooked at {target:#x}"),
        Err(err) => return format!("gateway: hook failed: {err}"),
    };
    match outbound {
        Ok(out) => {
            PHOENIX_ALLOC.store(out.alloc, Ordering::Release);
            PHOENIX_DROP_STRING.store(out.drop_string, Ordering::Release);
            EVENTS_PUSH.store(out.events_push, Ordering::Release);
            #[cfg(target_arch = "aarch64")]
            let enc_detour = eq_gateway_encode_entry as *const () as usize;
            #[cfg(not(target_arch = "aarch64"))]
            let enc_detour = encode_detour as *const () as usize;
            // SAFETY: both targets start their respective Phoenix functions and detours match their ABIs.
            let push_ok = out.push_fg.map(|push_fg| unsafe {
                Hook::install(push_fg, push_fg_detour as *const () as usize, &OUT_PUSH_TRAMP)
            });
            let enc_ok = unsafe { Hook::install(out.encode, enc_detour, &OUT_ENCODE_TRAMP) };
            match (push_ok, enc_ok) {
                (Some(Ok(_)), Ok(_)) => format!(
                    "{inbound_status}, outbound hooked at {:#x} and {:#x}",
                    out.push_fg.unwrap_or_default(),
                    out.encode
                ),
                (None, Ok(_)) => format!("{inbound_status}, outbound hooked at {:#x}", out.encode),
                (Some(Err(e)), _) | (_, Err(e)) => format!("{inbound_status} (outbound hook failed: {e})"),
            }
        }
        Err(err) => format!("{inbound_status} (outbound unavailable: {err})"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_the_frame_handler() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let frame = super::frame(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "gateway").address("frame_handler", frame);
        }
    }

    #[test]
    fn locates_the_outbound_gateway_hooks() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let fh = super::frame(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let out = super::locate_outbound(&image, fh).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "gateway_outbound");
            pins.address("encode", out.encode);
            pins.pin("push_fg", out.push_fg.map(|at| Address(at - image.base)));
            pins.address("events_push", out.events_push);
            pins.address("alloc", out.alloc);
            pins.address("drop_string", out.drop_string);
        }
    }
}
