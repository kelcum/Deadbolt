// Phoenix's send_message op copies the content into a CreateMessage inside its poll,
// before it builds the local echo, so a rewrite here shows up everywhere.
// See docs/re/messages.md.

use std::cell::Cell;
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::LocalKey;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use serde_json::{json, Value};

use crate::api::gateway::{self, Verdict};
use crate::api::rest;
use crate::log;
use crate::utils::arm64::{self, Addressing, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::{choose, Image, Survivors};

static POLL: AtomicUsize = AtomicUsize::new(0);
static CREATE: AtomicUsize = AtomicUsize::new(0);
static CHANNEL: AtomicUsize = AtomicUsize::new(0);
static OUTBOX: AtomicUsize = AtomicUsize::new(0);
static FLAG: AtomicUsize = AtomicUsize::new(0);
static SEND_FAIL: AtomicU8 = AtomicU8::new(0);
static POST_CHANNEL: AtomicUsize = AtomicUsize::new(0);
static POST_NONCE: AtomicUsize = AtomicUsize::new(0);
static SEND_BYTES: AtomicUsize = AtomicUsize::new(0);
static LOCAL_DELETE: AtomicUsize = AtomicUsize::new(0);
static BODY: AtomicUsize = AtomicUsize::new(0);
static STATIC_BYTES: OnceLock<rest::StaticBytesVtable> = OnceLock::new();
static LAYOUT: OnceLock<&'static rest::Layout> = OnceLock::new();
static CANCELLED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static FLAGGED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static INTERNED_ROUTES: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

fn intern_route(route: &str) -> Option<&'static str> {
    let mut guard = INTERNED_ROUTES.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(route) {
        return Some(existing);
    }
    if set.len() >= 4096 {
        return None;
    }
    let leaked: &'static str = Box::leak(route.to_owned().into_boxed_str());
    set.insert(leaked);
    Some(leaked)
}

thread_local! {
    static FUTURE: Cell<usize> = const { Cell::new(0) };
    static POST: Cell<usize> = const { Cell::new(0) };
}

#[cfg(not(target_arch = "aarch64"))]
type Poll = extern "C-unwind" fn(usize, usize, usize) -> usize;
#[cfg(not(target_arch = "aarch64"))]
type Create = extern "C-unwind" fn(usize, *const u8, usize, u64) -> usize;
type Lookup = extern "C-unwind" fn(usize, usize) -> usize;

struct Restore(&'static LocalKey<Cell<usize>>, usize);

impl Drop for Restore {
    fn drop(&mut self) {
        self.0.set(self.1);
    }
}

#[cfg(not(target_arch = "aarch64"))]
extern "C-unwind" fn poll(out: usize, future: usize, cx: usize) -> usize {
    let original: Poll = unsafe { std::mem::transmute(POLL.load(Ordering::Acquire)) };
    let _restore = Restore(&FUTURE, FUTURE.replace(future));
    original(out, future, cx)
}

#[cfg(not(target_arch = "aarch64"))]
extern "C-unwind" fn create(out: usize, text: *const u8, len: usize, nonce: u64) -> usize {
    let original: Create = unsafe { std::mem::transmute(CREATE.load(Ordering::Acquire)) };
    let future = FUTURE.get();
    if future == 0 {
        return original(out, text, len, nonce);
    }
    // SAFETY: the op future outlives its poll, and the content is a &str.
    let (channel, content) = unsafe {
        let channel = ((future + CHANNEL.load(Ordering::Relaxed)) as *const u64).read_unaligned();
        let bytes = if len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(text, len)
        };
        (channel, std::str::from_utf8(bytes).unwrap_or_default())
    };
    let data = json!({ "channelId": channel.to_string(), "content": content, "nonce": nonce.to_string(), "flags": 0 });
    let verdict = catch_unwind(AssertUnwindSafe(|| gateway::local("equicord:send", data.to_string())));
    match verdict {
        Ok(Some(Verdict::Replace(json))) => {
            let message: Value = serde_json::from_str(&json).unwrap_or_default();
            // The poll sets the CreateMessage flags after this returns, so they are added to the POST body instead.
            let flags = message["flags"].as_u64().unwrap_or(0);
            if let (true, Ok(mut flagged)) = (flags != 0, FLAGGED.lock()) {
                if flagged.len() == 64 {
                    flagged.remove(0);
                }
                flagged.push((nonce, flags));
            }
            match message["content"].as_str() {
                Some(content) => original(out, content.as_ptr(), content.len(), nonce),
                None => original(out, text, len, nonce),
            }
        }
        Ok(Some(Verdict::Drop)) => {
            // The echo is built after this call, so the outbox fails the send instead.
            if let Ok(mut cancelled) = CANCELLED.lock() {
                if cancelled.len() == 64 {
                    cancelled.remove(0);
                }
                cancelled.push((channel, nonce));
            }
            log("messages: a plugin cancelled a send");
            original(out, text, len, nonce)
        }
        _ => original(out, text, len, nonce),
    }
}

// On AArch64, both `send::poll` and `CreateMessage::new` receive `out` (`sret`) in x8.
#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_messages_poll_entry",
    "_eq_messages_poll_entry:",
    "mov x2, x8",
    "b _eq_messages_poll_detour",
    ".globl _eq_messages_create_entry",
    "_eq_messages_create_entry:",
    "mov x3, x8",
    "b _eq_messages_create_detour",
);

#[cfg(target_arch = "aarch64")]
extern "C-unwind" {
    fn eq_messages_poll_entry();
    fn eq_messages_create_entry();
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C-unwind" fn eq_messages_poll_detour(future: usize, cx: usize, out: *mut u8) -> arm64::Pair {
    let tramp = POLL.load(Ordering::Acquire);
    let _restore = Restore(&FUTURE, FUTURE.replace(future));
    // SAFETY: set before entry is patched, preserving x8 (`out`).
    unsafe { arm64::call_sret(tramp, out, [future, cx, 0, 0, 0, 0, 0, 0]) }
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C-unwind" fn eq_messages_create_detour(text: *const u8, len: usize, nonce: u64, out: *mut u8) -> arm64::Pair {
    let tramp = CREATE.load(Ordering::Acquire);
    let call = |text: *const u8, len: usize| {
        // SAFETY: set before entry is patched, preserving x8 (`out`).
        unsafe { arm64::call_sret(tramp, out, [text as usize, len, nonce as usize, 0, 0, 0, 0, 0]) }
    };
    let future = FUTURE.get();
    if future == 0 {
        return call(text, len);
    }
    // SAFETY: the op future outlives its poll, and the content is a &str.
    let (channel, content) = unsafe {
        let channel = ((future + CHANNEL.load(Ordering::Relaxed)) as *const u64).read_unaligned();
        let bytes = if len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(text, len)
        };
        (channel, std::str::from_utf8(bytes).unwrap_or_default())
    };
    let data = json!({ "channelId": channel.to_string(), "content": content, "nonce": nonce.to_string(), "flags": 0 });
    let verdict = catch_unwind(AssertUnwindSafe(|| gateway::local("equicord:send", data.to_string())));
    match verdict {
        Ok(Some(Verdict::Replace(json))) => {
            let message: Value = serde_json::from_str(&json).unwrap_or_default();
            let flags = message["flags"].as_u64().unwrap_or(0);
            if let (true, Ok(mut flagged)) = (flags != 0, FLAGGED.lock()) {
                if flagged.len() == 64 {
                    flagged.remove(0);
                }
                flagged.push((nonce, flags));
            }
            match message["content"].as_str() {
                Some(content) => call(content.as_ptr(), content.len()),
                None => call(text, len),
            }
        }
        Ok(Some(Verdict::Drop)) => {
            if let Ok(mut cancelled) = CANCELLED.lock() {
                if cancelled.len() == 64 {
                    cancelled.remove(0);
                }
                cancelled.push((channel, nonce));
            }
            log("messages: a plugin cancelled a send");
            call(text, len)
        }
        _ => call(text, len),
    }
}

extern "C-unwind" fn post(future: usize, cx: usize) -> usize {
    let original: Lookup = unsafe { std::mem::transmute(OUTBOX.load(Ordering::Acquire)) };
    let _restore = Restore(&POST, POST.replace(future));
    original(future, cx)
}

// Answering "send_fail_100" makes the outbox fail the POST with Phoenix's own error.
extern "C-unwind" fn flag(client: usize, index: usize) -> usize {
    let original: Lookup = unsafe { std::mem::transmute(FLAG.load(Ordering::Acquire)) };
    let future = POST.get();
    if future == 0 || index as u8 != SEND_FAIL.load(Ordering::Relaxed) {
        return original(client, index);
    }
    // SAFETY: the outbox future outlives its poll.
    let target = unsafe {
        let read = |at: &AtomicUsize| ((future + at.load(Ordering::Relaxed)) as *const u64).read_unaligned();
        (read(&POST_CHANNEL), read(&POST_NONCE))
    };
    if CANCELLED.lock().is_ok_and(|cancelled| cancelled.contains(&target)) {
        log("messages: blocked a cancelled send");
        return 1;
    }
    original(client, index)
}

extern "C" {
    fn eq_send_bytes();
}

// send_bytes returns a fat pointer in rax:rdx and takes stack arguments, so the
// detour is a shim: it returns the cancelled future or tail jumps to the original.
#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl eq_send_bytes",
    ".p2align 4",
    "eq_send_bytes:",
    "    push rcx",
    "    push rdx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x58",
    "    mov rax, [rsp + 0xa0]",
    "    mov [rsp + 0x20], rax",
    "    mov rax, [rsp + 0xa8]",
    "    mov [rsp + 0x28], rax",
    "    lea rax, [rsp + 0x40]",
    "    mov [rsp + 0x30], rax",
    "    mov qword ptr [rsp + 0x38], 0",
    "    call {edit}",
    "    test al, al",
    "    jnz 2f",
    "    add rsp, 0x58",
    "    pop r9",
    "    pop r8",
    "    pop rdx",
    "    pop rcx",
    "    jmp qword ptr [rip + {original}]",
    "2:",
    "    mov rax, [rsp + 0x40]",
    "    mov rdx, [rsp + 0x48]",
    "    add rsp, 0x78",
    "    ret",
    edit = sym edit,
    original = sym SEND_BYTES,
);

// On AArch64, send_bytes takes 6 args in x0..x5 and returns a fat pointer in x0:x1.
#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_send_bytes",
    ".p2align 2",
    "_eq_send_bytes:",
    "    stp x29, x30, [sp, #-80]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    add x6, sp, #64",
    "    add x7, sp, #32",
    "    bl {edit}",
    "    cbnz w0, 2f",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x29, x30, [sp], #80",
    "    adrp x16, {original}@PAGE",
    "    ldr x16, [x16, {original}@PAGEOFF]",
    "    br x16",
    "2:",
    "    ldp x0, x1, [sp, #64]",
    "    ldp x29, x30, [sp], #80",
    "    ret",
    edit = sym edit,
    original = sym SEND_BYTES,
);

#[repr(C)]
struct RefusedPoll([u64; 4]);

// Box<dyn Future> for send_bytes. Size 0 so Phoenix never frees it.
#[repr(C)]
struct FutureVtable {
    drop: extern "C" fn(usize),
    size: usize,
    align: usize,
    poll: unsafe extern "C" fn(usize, usize) -> RefusedPoll,
}

extern "C" fn keep(_: usize) {}

// Ready(Err) with the error variant that only holds a String. Capacity 0 is never freed.
// Returning a 32-byte #[repr(C)] struct by value uses indirect sret in x8 on AArch64 and
// arg0 on x86_64, matching Phoenix's `Poll<Result<..., Error>>` ABI without touching `self`.
unsafe extern "C" fn refuse(_: usize, _: usize) -> RefusedPoll {
    const REASON: &str = "Cancelled by a plugin";
    RefusedPoll([2, 0, REASON.as_ptr() as u64, REASON.len() as u64])
}

static REFUSED: FutureVtable = FutureVtable {
    drop: keep,
    size: 0,
    align: 8,
    poll: refuse,
};

const GET_METHOD: u8 = 1;
const POST_METHOD: u8 = 2;
const PUT_METHOD: u8 = 3;
const DELETE_METHOD: u8 = 4;
const PATCH: u8 = 8;
const JSON_TYPE: &str = "application/json";

fn method_name(code: u8) -> Option<&'static str> {
    match code {
        GET_METHOD => Some("GET"),
        POST_METHOD => Some("POST"),
        PUT_METHOD => Some("PUT"),
        DELETE_METHOD => Some("DELETE"),
        PATCH => Some("PATCH"),
        _ => None,
    }
}

extern "C" fn edit(
    _client: usize,
    method: *const u8,
    route: *const u8,
    len: usize,
    body: *const u64,
    options: *mut u64,
    out: *mut [usize; 2],
    route_slot: *mut [usize; 2],
) -> bool {
    // SAFETY: send_bytes gets a Method, a borrowed route, an optional &Value and
    // options of the checked layout's size that live in the caller's future.
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let (Some(layout), Some(&static_bytes)) = (LAYOUT.get(), STATIC_BYTES.get()) else {
            return false;
        };
        let method_code = *method;
        let sending = method_code == POST_METHOD;
        let has_rest_hook = gateway::has_before("equicord:rest-before");
        let typed = |at: usize| *options.add(at / 8) != u64::MAX;
        let custom_body = typed(layout.content_type) || layout.parts_content_type.is_some_and(typed);

        if !has_rest_hook {
            if body.is_null() || (!sending && method_code != PATCH) || custom_body {
                return false;
            }
            let has_flagged = FLAGGED.lock().is_ok_and(|flagged| !flagged.is_empty());
            let has_cancelled = CANCELLED.lock().is_ok_and(|cancelled| !cancelled.is_empty());
            if sending && !has_flagged && !has_cancelled {
                return false;
            }
        }

        let route = std::str::from_utf8(std::slice::from_raw_parts(route, len)).unwrap_or_default();
        let message_route = route.strip_prefix("/channels/").and_then(|ids| match method_code {
            POST_METHOD => Some((ids.strip_suffix("/messages")?, None)),
            PATCH => ids
                .split_once("/messages/")
                .map(|(channel, message)| (channel, Some(message))),
            _ => None,
        });
        let valid_message_route = message_route.filter(|&(channel, message)| {
            ![Some(channel), message]
                .into_iter()
                .flatten()
                .any(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()))
        });
        if !has_rest_hook && valid_message_route.is_none() {
            return false;
        }

        let mut json: Option<Value> = None;
        if !body.is_null() && !custom_body {
            let mut built = [0u64; 13];
            let defaults = rest::defaults(layout);
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                BODY.load(Ordering::Relaxed),
                built.as_mut_ptr().cast(),
                [body as usize, defaults.as_ptr() as usize, 0, 0, 0, 0, 0, 0],
            );
            #[cfg(not(target_arch = "aarch64"))]
            {
                let build: extern "C-unwind" fn(*mut u64, *const u64, *const u64) =
                    std::mem::transmute(BODY.load(Ordering::Relaxed));
                build(built.as_mut_ptr(), body, defaults.as_ptr());
            }
            if built[0] == u64::MAX && built[1] == 1 {
                json = serde_json::from_str(&rest::take_bytes(built.as_mut_ptr().add(2))).ok();
            }
        }

        let mut dirty = false;

        // Refuse any POST /channels/<id>/messages cancelled by onBeforeMessageSend / commands
        // and apply any flags queued by onBeforeMessageSend.
        if let (Some((ch_str, None)), Some(ref mut payload)) = (valid_message_route, json.as_mut()) {
            let nonce = payload["nonce"].as_str().and_then(|nonce| nonce.parse::<u64>().ok());
            let ch_u64 = ch_str.parse::<u64>().ok();
            let is_cancelled = CANCELLED.lock().ok().is_some_and(|mut cancelled| {
                if let Some(at) = cancelled
                    .iter()
                    .position(|&(c, n)| Some(n) == nonce && (ch_u64.is_none() || Some(c) == ch_u64))
                {
                    cancelled.remove(at);
                    true
                } else {
                    false
                }
            });
            if is_cancelled {
                log("messages: refused cancelled send at HTTP layer");
                out.write([&REFUSED as *const FutureVtable as usize; 2]);
                return true;
            }
            let flags = FLAGGED.lock().ok().and_then(|mut flagged| {
                let at = flagged.iter().position(|&(other, _)| Some(other) == nonce)?;
                Some(flagged.remove(at).1)
            });
            if let Some(flags) = flags {
                payload["flags"] = (payload["flags"].as_u64().unwrap_or(0) | flags).into();
                dirty = true;
            }
        }

        // Run generic onBeforeRestRequest interceptors.
        if has_rest_hook {
            if let Some(name) = method_name(method_code) {
                let data = json!({
                    "method": name,
                    "url": route,
                    "body": json.as_ref().unwrap_or(&Value::Null),
                });
                match gateway::local("equicord:rest-before", data.to_string()) {
                    Some(Verdict::Drop) => {
                        log(&format!("rest: a plugin cancelled {name} {route}"));
                        out.write([&REFUSED as *const FutureVtable as usize; 2]);
                        return true;
                    }
                    Some(Verdict::Replace(next)) => {
                        let next: Value = serde_json::from_str(&next).unwrap_or_default();
                        if !next["body"].is_null() && json.as_ref() != Some(&next["body"]) {
                            json = Some(next["body"].clone());
                            dirty = true;
                        }
                        if !route_slot.is_null() {
                            if let Some(new_url) = next["url"]
                                .as_str()
                                .filter(|u| u.starts_with('/') && u.len() <= 4096 && *u != route)
                            {
                                if let Some(interned) = intern_route(new_url) {
                                    route_slot.write([interned.as_ptr() as usize, interned.len()]);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Run message edit interceptors for PATCH /channels/<id>/messages/<msg_id>.
        if let (Some((channel, Some(message))), Some(ref mut payload)) = (valid_message_route, json.as_mut()) {
            if let Some(content) = payload["content"].as_str().map(str::to_owned) {
                let data = json!({ "channelId": channel, "messageId": message, "content": content });
                match gateway::local("equicord:edit", data.to_string()) {
                    Some(Verdict::Drop) => {
                        log("messages: a plugin cancelled an edit");
                        out.write([&REFUSED as *const FutureVtable as usize; 2]);
                        return true;
                    }
                    Some(Verdict::Replace(next)) => {
                        let next: Value = serde_json::from_str(&next).unwrap_or_default();
                        if let Some(next) = next["content"].as_str().filter(|next| *next != content) {
                            payload["content"] = next.into();
                            dirty = true;
                        }
                    }
                    _ => {}
                }
            }
        }

        if dirty && !custom_body {
            if let Some(payload) = json {
                // Phoenix's static Bytes vtable needs data that lives forever.
                let body: &'static [u8] = Vec::leak(payload.to_string().into_bytes());
                let options = std::slice::from_raw_parts_mut(options, layout.size / 8);
                rest::put_body(options, layout, JSON_TYPE, body, static_bytes);
            }
        }
        false
    }))
    .unwrap_or(false)
}

fn decode(image: &Image, start: usize, end: usize) -> Decoder<'_> {
    let bytes = image.read(start, end - start).unwrap_or_default();
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
}

fn decoded_arm64(image: &Image, start: usize, end: usize) -> Vec<(usize, u32, Ins)> {
    let bytes = image.read(start, end.saturating_sub(start)).unwrap_or_default();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .map(|(i, chunk)| {
            let at = start + i * 4;
            let word = u32::from_le_bytes(*chunk);
            (at, word, arm64::decode(word, at))
        })
        .collect()
}

fn arm64_addresses(image: &Image, start: usize, end: usize) -> Vec<usize> {
    let insns = decoded_arm64(image, start, end);
    let mut out = Vec::new();
    for i in 0..insns.len() {
        match insns[i].2 {
            Ins::Adr { target, .. } => out.push(target),
            Ins::Adrp { rd, page } => {
                for &(_, word, next) in insns[i + 1..].iter().take(8) {
                    if let Ins::Add {
                        rn, imm, flags: false, ..
                    } = next
                    {
                        if rn == rd {
                            out.push(page.wrapping_add(imm as usize));
                        }
                    }
                    if arm64::writes_gpr(word, rd)
                        || matches!(next, Ins::B(_) | Ins::Bl(_) | Ins::Br(_) | Ins::Blr(_) | Ins::Ret)
                    {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

// Of the poll's callees only CreateMessage::new loads "unknown", its default mobile_network_type.
fn create_fn(image: &Image, (start, end): (usize, usize)) -> Result<usize, String> {
    let mut found: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .filter_map(|(_, target)| image.function_bounds(target).filter(|&(from, _)| from == target))
        .filter(|&(from, to)| {
            if image.arm64 {
                arm64_addresses(image, from, to)
                    .into_iter()
                    .any(|addr| image.read(addr, 7) == Some(&b"unknown"[..]))
            } else {
                decode(image, from, to).into_iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Lea
                        && ins.is_ip_rel_memory_operand()
                        && image.read(ins.ip_rel_memory_address() as usize, 7) == Some(&b"unknown"[..])
                })
            }
        })
        .map(|(from, _)| from)
        .collect();
    found.sort_unstable();
    found.dedup();
    let [target] = found[..] else {
        return Err(format!(
            "messages: CreateMessage::new not unique ({} matches)",
            found.len()
        ));
    };
    Ok(target)
}

// On its first poll the op moves the channel id within the future: the first store
// through rdx copies a value just loaded through rdx.
fn channel_offset(image: &Image, (start, end): (usize, usize)) -> Result<usize, String> {
    if image.arm64 {
        let insns = decoded_arm64(image, start, end.min(start + 0x140));
        // Future arrives in x0 (when sret is x8) or x1 (when sret is x0); track its register copies.
        for start_reg in [0u8, 1u8] {
            let mut fut_regs = vec![start_reg];
            let mut loaded_from_fut: [bool; 32] = [false; 32];
            for &(_, word, ins) in &insns {
                match ins {
                    Ins::MovReg { rd, rm } if rd < 31 => {
                        if fut_regs.contains(&rm) {
                            if !fut_regs.contains(&rd) {
                                fut_regs.push(rd);
                            }
                            loaded_from_fut[rd as usize] = false;
                            continue;
                        }
                        loaded_from_fut[rd as usize] = loaded_from_fut.get(rm as usize).copied().unwrap_or(false);
                        continue;
                    }
                    Ins::Load {
                        rt,
                        rn,
                        size: 8,
                        mode: Addressing::Offset,
                        simd: false,
                        ..
                    } if fut_regs.contains(&rn) && rt < 31 => {
                        loaded_from_fut[rt as usize] = true;
                        fut_regs.retain(|&r| r != rt);
                        continue;
                    }
                    Ins::Store {
                        rt,
                        rn,
                        offset,
                        size: 8,
                        mode: Addressing::Offset,
                        simd: false,
                    } if fut_regs.contains(&rn) && rt < 31 && loaded_from_fut[rt as usize] && offset >= 0 => {
                        return Ok(offset as usize);
                    }
                    _ => {}
                }
                for r in 0..31u8 {
                    if arm64::writes_gpr(word, r) {
                        fut_regs.retain(|&reg| reg != r);
                        loaded_from_fut[r as usize] = false;
                    }
                }
            }
        }
        return Err("messages: channel id offset missing".to_owned());
    }
    let code: Vec<_> = decode(image, start, end).into_iter().take(64).collect();
    code.windows(2)
        .find(|pair| {
            pair[0].code() == Code::Mov_r64_rm64
                && pair[0].memory_base() == Register::RDX
                && pair[1].code() == Code::Mov_rm64_r64
                && pair[1].memory_base() == Register::RDX
                && pair[1].op1_register() == pair[0].op0_register()
        })
        .map(|pair| pair[1].memory_displacement64() as usize)
        .ok_or_else(|| "messages: channel id offset missing".to_owned())
}

fn locate(image: &Image) -> Result<(usize, usize, usize), String> {
    choose(
        image.functions_at_column(b"messages.rs", 79),
        Survivors::One,
        |bounds| Ok((bounds.0, create_fn(image, bounds)?, channel_offset(image, bounds)?)),
    )
    .named("messages: send poll")
}

// The fault flag lookups load a name table with "send_fail_100" at some index, the nearest table start
// below the name's slot that code loads. The POST poll is the caller that passes that index as
// `mov rcx, [fut+client]; mov dl, index`. It later passes the client, channel id and nonce in rcx,
// rdx and r8, loaded from the future in that order.
fn outbox(image: &Image) -> Result<(usize, usize, u8, usize, usize), String> {
    let names = image.find(b"send_fail_100");
    if names.is_empty() {
        return Err("messages: send_fail_100 not found".to_owned());
    }
    let mut lookups: Vec<usize> = names
        .iter()
        .flat_map(|&name| image.pointer_refs(name))
        .filter_map(|slot| {
            (0..=usize::from(u8::MAX))
                .map_while(|index| slot.checked_sub(8 * index))
                .map(|table| image.lea_refs(table))
                .find(|loads| !loads.is_empty())
        })
        .flatten()
        .filter_map(|site| image.function_start(site))
        .collect();
    lookups.sort_unstable();
    lookups.dedup();
    let mut callers: Vec<(usize, usize)> = lookups
        .into_iter()
        .flat_map(|lookup| image.call_refs(lookup))
        .filter_map(|site| image.function_bounds(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    choose(callers, Survivors::One, |bounds| post_poll(image, bounds, &names)).named("messages: outbox poll")
}

fn post_poll(
    image: &Image,
    (start, end): (usize, usize),
    names: &[usize],
) -> Result<(usize, usize, u8, usize, usize), String> {
    if image.arm64 {
        let insns = decoded_arm64(image, start, end);
        let mut found_lookup = None;
        for (i, &(_, _, ins)) in insns.iter().enumerate() {
            let Ins::Bl(lookup) = ins else { continue };
            let window = &insns[i.saturating_sub(6)..i];
            let index = window.iter().rev().find_map(|&(_, _, ins)| match ins {
                Ins::Mov { rd: 1, imm } if imm <= u64::from(u8::MAX) => Some(imm as u8),
                _ => None,
            });
            let client = window.iter().rev().find_map(|&(_, _, ins)| match ins {
                Ins::Load {
                    rt: 0,
                    rn,
                    offset,
                    size: 8,
                    mode: Addressing::Offset,
                    simd: false,
                } if rn != 31 && offset >= 0 => Some((rn, offset as usize)),
                _ => None,
            });
            let (Some(index), Some((base_reg, client))) = (index, client) else {
                continue;
            };
            let matches_name = image.function_bounds(lookup).is_some_and(|(from, to)| {
                from == lookup
                    && arm64_addresses(image, from, to).into_iter().any(|table| {
                        image
                            .read(table + 8 * usize::from(index), 8)
                            .is_some_and(|word| names.contains(&usize::from_le_bytes(word.try_into().unwrap())))
                    })
            });
            if matches_name {
                found_lookup = Some((lookup, index, base_reg, client));
                break;
            }
        }
        let (lookup, index, base_reg, client) = found_lookup.ok_or("messages: send_fail_100 lookup not found")?;
        // Find where client, channel, and nonce are loaded into x0, x1, x2 from the future (`base_reg`).
        let mut channel_nonce = None;
        for i in 0..insns.len() {
            if let Ins::Bl(_) = insns[i].2 {
                let window = &insns[i.saturating_sub(8)..i];
                let mut r0 = None;
                let mut r1 = None;
                let mut r2 = None;
                for &(_, _, ins) in window {
                    match ins {
                        Ins::Load {
                            rt,
                            rn,
                            offset,
                            size: 8,
                            mode: Addressing::Offset,
                            simd: false,
                        } if rn == base_reg && offset >= 0 => match rt {
                            0 => r0 = Some(offset as usize),
                            1 => r1 = Some(offset as usize),
                            2 => r2 = Some(offset as usize),
                            _ => {}
                        },
                        Ins::LoadPair {
                            rt,
                            rt2,
                            rn,
                            offset,
                            size: 8,
                            mode: Addressing::Offset,
                            simd: false,
                        } if rn == base_reg && offset >= 0 => {
                            let o0 = offset as usize;
                            let o1 = o0 + 8;
                            match rt {
                                0 => r0 = Some(o0),
                                1 => r1 = Some(o0),
                                2 => r2 = Some(o0),
                                _ => {}
                            }
                            match rt2 {
                                0 => r0 = Some(o1),
                                1 => r1 = Some(o1),
                                2 => r2 = Some(o1),
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                if r0 == Some(client) {
                    if let (Some(ch), Some(nonce)) = (r1, r2) {
                        channel_nonce = Some((ch, nonce));
                        break;
                    }
                }
            }
        }
        let (channel, nonce) = channel_nonce.ok_or("messages: outbox channel and nonce offsets missing")?;
        return Ok((start, lookup, index, channel, nonce));
    }
    let code: Vec<_> = decode(image, start, end).into_iter().collect();
    let loads = |ins: &Instruction, register: Register| {
        ins.code() == Code::Mov_r64_rm64
            && ins.op0_register() == register
            && ins.op1_kind() == OpKind::Memory
            && !ins.is_ip_rel_memory_operand()
    };
    let (lookup, index, client) = code
        .windows(3)
        .filter(|ins| {
            loads(&ins[0], Register::RCX)
                && ins[1].code() == Code::Mov_r8_imm8
                && ins[1].op0_register() == Register::DL
                && ins[2].code() == Code::Call_rel32_64
        })
        .map(|ins| {
            (
                ins[2].near_branch_target() as usize,
                ins[1].immediate8(),
                ins[0].memory_displacement64(),
            )
        })
        .find(|&(lookup, index, _)| {
            image.function_bounds(lookup).is_some_and(|(from, to)| {
                from == lookup
                    && decode(image, from, to).into_iter().any(|ins| {
                        ins.code() == Code::Lea_r64_m
                            && ins.is_ip_rel_memory_operand()
                            && image
                                .read(ins.ip_rel_memory_address() as usize + 8 * index as usize, 8)
                                .is_some_and(|word| names.contains(&usize::from_le_bytes(word.try_into().unwrap())))
                    })
            })
        })
        .ok_or("messages: send_fail_100 lookup not found")?;
    let (channel, nonce) = code
        .windows(3)
        .find(|ins| {
            loads(&ins[0], Register::RCX)
                && loads(&ins[1], Register::RDX)
                && loads(&ins[2], Register::R8)
                && ins[0].memory_displacement64() == client
                && ins.iter().all(|load| load.memory_base() == ins[0].memory_base())
        })
        .map(|ins| {
            (
                ins[1].memory_displacement64() as usize,
                ins[2].memory_displacement64() as usize,
            )
        })
        .ok_or("messages: outbox channel and nonce offsets missing")?;
    Ok((start, lookup, index, channel, nonce))
}

extern "C-unwind" fn local_delete_detour(client: usize, channel_id: u64, message_id: u64) {
    let keep = catch_unwind(AssertUnwindSafe(|| {
        let data = json!({
            "channelId": channel_id.to_string(),
            "id": message_id.to_string(),
        });
        matches!(
            gateway::local("equicord:local-message-delete", data.to_string()),
            Some(Verdict::Drop)
        )
    }))
    .unwrap_or(false);
    if keep {
        return;
    }
    let original: extern "C-unwind" fn(usize, u64, u64) =
        unsafe { std::mem::transmute(LOCAL_DELETE.load(Ordering::Acquire)) };
    original(client, channel_id, message_id);
}

// Locate Phoenix's `Client::delete_message_locally(client, channel_id, message_id)` called
// by the `delete_message` op right after `DELETE /channels/{id}/messages/{id}` completes.
// Zero hex byte patterns: anchors on the `/channels/.../messages/` route string, finds the
// enclosing op function that passes `DELETE_METHOD` (4) in `x1`, and resolves its repeated
// local-delete callee.
#[cfg(any(target_arch = "aarch64", test))]
pub(crate) fn locate_local_delete(image: &Image, _send_bytes: usize) -> Result<usize, String> {
    if !image.arm64 {
        return Err("local_delete locator is ARM64-only".to_owned());
    }
    let mut route_addrs = Vec::new();
    for at in image.find(b"/messages/") {
        // Check if `/channels/` immediately precedes `/messages/` (e.g. `\x0a/channels/\x0a/messages/`).
        let base = at.saturating_sub(16);
        let Some(window) = image.read(base, (at - base) + 10) else {
            continue;
        };
        if let Some(ch_pos) = window.windows(10).position(|w| w == b"/channels/") {
            let start = base + ch_pos;
            route_addrs.push(start);
            if start > 0 {
                route_addrs.push(start - 1);
            }
        }
    }
    route_addrs.sort_unstable();
    route_addrs.dedup();

    let mut delete_polls = Vec::new();
    for addr in route_addrs {
        for site in image.lea_refs(addr) {
            let Some((from, to)) = image.function_bounds(site) else {
                continue;
            };
            // Verify this function loads `x1 = &DELETE_METHOD` (byte `4`) right before a `bl`.
            let insns = decoded_arm64(image, from, to);
            let mut has_delete_method = false;
            for i in 0..insns.len() {
                if let Ins::Adrp { rd: 1, page } = insns[i].2 {
                    for &(_, word, next) in insns[i + 1..].iter().take(6) {
                        if let Ins::Add {
                            rd: 1,
                            rn: 1,
                            imm,
                            flags: false,
                        } = next
                        {
                            let ptr = page.wrapping_add(imm as usize);
                            if image.read(ptr, 1) == Some(&[DELETE_METHOD]) {
                                has_delete_method = true;
                            }
                            break;
                        }
                        if arm64::writes_gpr(word, 1) {
                            break;
                        }
                    }
                    if has_delete_method {
                        break;
                    }
                }
            }
            // Newer builds write the method to the stack: `movi vN.16b, #4; str qN, [sp, #off]; add x1, sp, #off`.
            has_delete_method |= insns.iter().enumerate().any(|(i, &(_, _, ins))| {
                let Ins::Add {
                    rd: 1,
                    rn: 31,
                    imm,
                    flags: false,
                } = ins
                else {
                    return false;
                };
                let before = &insns[i.saturating_sub(4)..i];
                before.iter().any(|&(_, _, store)| match store {
                    Ins::Store {
                        rt,
                        rn: 31,
                        offset,
                        simd: true,
                        ..
                    } if offset == imm => before.iter().any(|&(_, _, set)| {
                        set == Ins::MoviBytes {
                            rd: rt,
                            imm: DELETE_METHOD,
                        }
                    }),
                    _ => false,
                })
            });
            if has_delete_method {
                delete_polls.push((from, to));
            }
        }
    }
    delete_polls.sort_unstable();
    delete_polls.dedup();
    if delete_polls.is_empty() {
        return Err("messages: delete_message op not found".to_owned());
    }

    let mut candidates = Vec::new();
    // Older builds call it twice from one op, 978c6be8 once from each of several delete ops.
    let mut counts = std::collections::HashMap::<usize, usize>::new();
    for (from, to) in delete_polls {
        for (_, target) in image.calls_in(from, to) {
            *counts.entry(target).or_insert(0) += 1;
        }
    }
    for (callee, count) in counts {
        if count < 2 {
            continue;
        }
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        if cs != callee || !(0x80..=0x240).contains(&(ce - cs)) {
            continue;
        }
        let insns = decoded_arm64(image, cs, ce);
        let has_0xb = insns
            .iter()
            .any(|&(_, _, ins)| matches!(ins, Ins::Mov { imm: 0xb, .. }));
        let has_9 = insns.iter().any(|&(_, _, ins)| matches!(ins, Ins::Mov { imm: 9, .. }));
        if has_0xb && has_9 && image.calls_in(cs, ce).len() >= 4 {
            candidates.push(callee);
        }
    }
    candidates.sort_unstable();
    candidates.dedup();
    // Newer builds also inline it into a copy that then announces the delete, which calls more.
    let calls = |at: usize| super::locate::external_callees_of(image, at);
    let plain: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&at| {
            candidates
                .iter()
                .all(|&other| calls(at).iter().all(|callee| calls(other).contains(callee)))
        })
        .collect();
    match plain[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "messages: delete_message_locally not unique ({} matches)",
            candidates.len()
        )),
    }
}

pub fn install(image: &Image) -> String {
    let (poll_at, create_at, channel) = match locate(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    let (post_at, flag_at, send_fail, post_channel, post_nonce) = match outbox(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    let native = match rest::resolved(image) {
        Ok(native) => native,
        Err(err) => return format!("messages: {err}"),
    };
    CHANNEL.store(channel, Ordering::Relaxed);
    SEND_FAIL.store(send_fail, Ordering::Relaxed);
    POST_CHANNEL.store(post_channel, Ordering::Relaxed);
    POST_NONCE.store(post_nonce, Ordering::Relaxed);
    BODY.store(native.body, Ordering::Relaxed);
    let _ = STATIC_BYTES.set(native.static_bytes);
    #[cfg(not(target_arch = "aarch64"))]
    let (create_entry, poll_entry) = (create as *const () as usize, poll as *const () as usize);
    #[cfg(target_arch = "aarch64")]
    let (create_entry, poll_entry) = (
        eq_messages_create_entry as *const () as usize,
        eq_messages_poll_entry as *const () as usize,
    );
    let mut hooks = vec![
        (create_at, create_entry, &CREATE),
        (poll_at, poll_entry, &POLL),
        (flag_at, flag as *const () as usize, &FLAG),
        (post_at, post as *const () as usize, &OUTBOX),
    ];
    let edits = native.layout();
    if let Ok(layout) = edits {
        let _ = LAYOUT.set(layout);
        hooks.push((native.send_bytes, eq_send_bytes as *const () as usize, &SEND_BYTES));
    }
    #[cfg(target_arch = "aarch64")]
    let local_delete = locate_local_delete(image, native.send_bytes).ok();
    #[cfg(not(target_arch = "aarch64"))]
    let local_delete: Option<usize> = None;
    if let Some(addr) = local_delete {
        hooks.push((addr, local_delete_detour as *const () as usize, &LOCAL_DELETE));
    }
    // SAFETY: each target starts a function with the ABI of its detour, and this runs before Phoenix has a thread.
    if let Err((_, err)) = unsafe { Hook::install_all(&hooks) } {
        return format!("messages: {err}");
    }
    let del_suffix = local_delete
        .map(|a| format!(" (local_delete={:#x})", a - image.base))
        .unwrap_or_default();
    match edits {
        Ok(_) => format!(
            "messages: hooked at {poll_at:#x}, {create_at:#x}, {post_at:#x}, {flag_at:#x} and {:#x}{del_suffix}",
            native.send_bytes
        ),
        Err(err) => format!(
            "messages: hooked at {poll_at:#x}, {create_at:#x}, {post_at:#x} and {flag_at:#x}{del_suffix}, edits not seen: {err}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use iced_x86::{Code, Register};

    use crate::utils::image::testing::load;
    use crate::utils::pins::{Index, Offset, Pins};

    #[test]
    fn locates_the_send_hooks() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (poll, create, channel) = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "messages.send");
            pins.address("poll", poll);
            pins.address("create_message", create);
            pins.pin("channel_offset", Offset(channel));
        }
    }

    #[test]
    fn locates_the_cancel_hooks() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (post, flag, index, channel, nonce) =
                super::outbox(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            assert_ne!(channel, nonce, "{variable}");
            let mut pins = Pins::open(&image, "messages.outbox");
            pins.address("post", post);
            pins.address("flag_lookup", flag);
            pins.pin("index", Index(usize::from(index)));
            pins.pin("channel_offset", Offset(channel));
            pins.pin("nonce_offset", Offset(nonce));
        }
    }

    #[test]
    fn a_missing_fault_flag_name_is_named_in_the_outbox_error() {
        let Some((mut memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let names = image.find(b"send_fail_100");
        assert!(!names.is_empty());
        let start = memory.as_ptr() as usize;
        // SAFETY: the image was loaded into `memory`, which stays alive and is only written here.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), memory.len() * 8) };
        for at in names {
            bytes[at - start..at - start + 13].fill(0);
        }
        assert_eq!(
            super::outbox(&image),
            Err("messages: send_fail_100 not found".to_owned())
        );
    }

    #[test]
    fn a_lookup_call_with_another_index_is_not_the_outbox_poll() {
        let Some((mut memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let (post, flag, index, _, _) = super::outbox(&image).unwrap();
        let (from, to) = image.function_bounds(post).unwrap();
        let code: Vec<_> = super::decode(&image, from, to).into_iter().collect();
        let sites: Vec<usize> = code
            .windows(2)
            .filter(|ins| {
                ins[0].code() == Code::Mov_r8_imm8
                    && ins[0].op0_register() == Register::DL
                    && ins[0].immediate8() == index
                    && ins[1].near_branch_target() as usize == flag
            })
            .map(|ins| ins[0].ip() as usize + 1)
            .collect();
        let [immediate] = sites[..] else {
            panic!("{} lookup calls with index {index}", sites.len());
        };
        assert_eq!(image.read(immediate - 1, 2), Some(&[0xb2, index][..]));
        let start = memory.as_ptr() as usize;
        // SAFETY: the image was loaded into `memory`, which stays alive and is only written here.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), memory.len() * 8) };
        bytes[immediate - start] = index.wrapping_add(1);
        let refused = super::outbox(&image).unwrap_err();
        assert!(refused.starts_with("messages: outbox poll not found ("), "{refused}");
        assert!(
            refused.ends_with(" candidates, last: messages: send_fail_100 lookup not found)"),
            "{refused}"
        );
    }

    #[test]
    fn refuse_writes_sret_without_dereferencing_self() {
        let mut out = [0u64; 4];
        let poll = super::REFUSED.poll as *const () as usize;
        // SAFETY: `super::refuse` ignores `self` (passed as sentinel `1`) and writes a 32-byte
        // `RefusedPoll` into `out` via the platform's indirect sret ABI (`x8` on AArch64).
        unsafe {
            #[cfg(target_arch = "aarch64")]
            crate::utils::arm64::call_sret(poll, out.as_mut_ptr().cast(), [1, 0, 0, 0, 0, 0, 0, 0]);
            #[cfg(not(target_arch = "aarch64"))]
            {
                let f: unsafe extern "C" fn(*mut u64, usize, usize) = std::mem::transmute(poll);
                f(out.as_mut_ptr(), 1, 0);
            }
        }
        assert_eq!(out[0], 2);
        assert_eq!(out[1], 0);
        let text = unsafe { std::slice::from_raw_parts(out[2] as *const u8, out[3] as usize) };
        assert_eq!(text, b"Cancelled by a plugin");
    }

    #[test]
    fn locates_local_delete_hook_macho() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let native = crate::api::rest::resolved(&image).expect("rest resolved");
        let addr = super::locate_local_delete(&image, native.send_bytes).expect("locate_local_delete");
        assert!(addr > image.base);
        let (from, to) = image.function_bounds(addr).expect("local_delete bounds");
        assert_eq!(from, addr);
        assert!(to - from >= 0x80 && to - from <= 0x240);
        Pins::open(&image, "messages.local_delete").address("delete_message_locally", addr);
    }
}
