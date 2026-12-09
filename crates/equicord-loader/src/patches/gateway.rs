// Phoenix's gateway session hands every inflated frame to one function. The frame
// is {ptr, len}, or {null, &Vec {cap, ptr, len}}. The slice form is only borrowed.
// Local events are fed to it from the session's timer tick too, and the timer is
// kept within LOCAL_WAKE ms so they land without a real frame. See docs/re/local-dispatch.md.

use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use discord_types::shared::gateway::ETF_VERSION;
use iced_x86::{Mnemonic, OpKind, Register};

use crate::api::gateway;
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

type Handle = extern "C-unwind" fn(*mut u8, *mut u8, *const [usize; 2], *const usize, u64, *mut u8) -> *mut u8;
type Tick = extern "C-unwind" fn(*mut u8, *mut u8, u64) -> *mut u8;
type Deadline = fn(*mut u8) -> Option<u64>;
const ARGUMENTS: usize = 6;
const LOCAL_WAKE: u64 = 500;

static TRAMPOLINE: Trampoline<Handle> = Trampoline::new();
static TICK: Trampoline<Tick> = Trampoline::new();
static DEADLINE: Trampoline<Deadline> = Trampoline::new();
static ETF: AtomicBool = AtomicBool::new(false);
static NOW: AtomicU64 = AtomicU64::new(0);
static ETF_SEEN: crate::LogOnce = crate::LogOnce::new();
static LOCAL_REFUSED: crate::LogOnce = crate::LogOnce::new();
// The handler's errors are 0x8000000000000000 and up, with the kind in the low byte.
const ERROR: u64 = 1 << 63;

// Phoenix panics may unwind through here.
extern "C-unwind" fn detour(
    out: *mut u8,
    session: *mut u8,
    frame: *const [usize; 2],
    wire: *const usize,
    now: u64,
    events: *mut u8,
) -> *mut u8 {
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
    let etf = bytes.first() == Some(&ETF_VERSION);
    if etf {
        ETF.store(true, Ordering::Relaxed);
        ETF_SEEN.log(|| "gateway: this session uses ETF, plugins will not see its events".to_owned());
    }
    NOW.store(now, Ordering::Relaxed);
    let result = handle(out, session, frame, bytes, wire, now, events);
    local(session, now, events);
    result
}

// Phoenix takes local events in on the gateway thread, into the event list it is about to run.
fn local(session: *mut u8, now: u64, events: *mut u8) {
    if ETF.load(Ordering::Relaxed) {
        return;
    }
    for bytes in catch_unwind(gateway::local_frames).unwrap_or_default() {
        let mut scratch = [0u64; 4];
        let frame = [bytes.as_ptr() as usize, bytes.len()];
        // The wire size and flag the slice wrappers pass for a frame read off the socket.
        let wire = [0, 0, 0, bytes.len(), 1];
        handle(
            scratch.as_mut_ptr().cast(),
            session,
            &frame,
            &bytes,
            wire.as_ptr(),
            now,
            events,
        );
        if scratch[0] & !0xff == ERROR {
            LOCAL_REFUSED.log(|| format!("gateway: Phoenix refused a local event (status {:#x})", scratch[0]));
        }
    }
}

fn handle(
    out: *mut u8,
    session: *mut u8,
    frame: *const [usize; 2],
    bytes: &[u8],
    wire: *const usize,
    now: u64,
    events: *mut u8,
) -> *mut u8 {
    // SAFETY: installed while the process is still starting, before any session exists.
    let original = unsafe { TRAMPOLINE.original() };
    let Some(dispatch) = catch_unwind(|| gateway::inbound(bytes)).ok().flatten() else {
        return original(out, session, frame, wire, now, events);
    };
    let result = match &dispatch.frame {
        Some(bytes) => {
            let frame = [bytes.as_ptr() as usize, bytes.len()];
            original(out, session, &frame, wire, now, events)
        }
        None => original(out, session, frame, wire, now, events),
    };
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| dispatch.finish()));
    result
}

// The session's timer tick acts only on deadlines that passed, so an early tick does nothing of its own.
extern "C-unwind" fn tick(events: *mut u8, session: *mut u8, now: u64) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let result = unsafe { TICK.original() }(events, session, now);
    NOW.store(now, Ordering::Relaxed);
    local(session, now, events);
    result
}

fn deadline(session: *mut u8) -> Option<u64> {
    // SAFETY: set before the entry is patched.
    let next = unsafe { DEADLINE.original() }(session)?;
    match NOW.load(Ordering::Relaxed) {
        0 => Some(next),
        now => Some(next.min(now.saturating_add(LOCAL_WAKE))),
    }
}

fn frame(image: &Image) -> Result<usize, String> {
    let mut inflate: Vec<(usize, usize)> = image
        .string_refs(b"gateway: zstd-stream failed; reconnecting with zlib-stream")
        .into_iter()
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    inflate.dedup();
    let [(start, end)] = inflate[..] else {
        return Err(format!("gateway: inflate fn not unique ({} matches)", inflate.len()));
    };
    // Of the inflate fn's callees only the frame handler inlines serde_json's serializer.
    let serializers = image.column_refs(b"ser.rs", 42);
    let found: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .filter_map(|(_, target)| image.function_at(target))
        .filter(|&(from, to)| serializers.iter().any(|site| (from..to).contains(site)))
        .map(|(from, _)| from)
        .collect();
    let target = unique(found, "gateway: frame handler")?;
    arguments::forwards(image, target, ARGUMENTS).map_err(|refusal| refusal.describe("gateway: frame handler"))?;
    Ok(target)
}

fn starts(image: &Image, sites: Vec<usize>) -> Vec<usize> {
    let mut found: Vec<usize> = sites
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

// The session loop calls the frame handler through small wrappers, one per frame form.
fn session_loop(image: &Image, frame: usize) -> Result<usize, String> {
    let wrappers = starts(image, image.callers(frame));
    let callers = wrappers
        .into_iter()
        .flat_map(|wrapper| image.callers(wrapper))
        .collect();
    unique(starts(image, callers), "gateway: session loop")
}

fn calls(image: &Image, function: usize) -> Vec<usize> {
    let Some((start, end)) = image.function_at(function) else {
        return Vec::new();
    };
    image
        .instructions(start, end - start)
        .unwrap_or_default()
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Call)
        .filter_map(|ins| match ins.op0_kind() {
            OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
            OpKind::Memory if ins.is_ip_rel_memory_operand() => image.read_usize(ins.ip_rel_memory_address() as usize),
            _ => None,
        })
        .collect()
}

// The tick is the one other function that pushes onto the frame handler's event list, and only the loop calls it.
fn tick_of(image: &Image, frame: usize, session_loop: usize) -> Result<usize, String> {
    let (start, end) = image.function_at(frame).ok_or("gateway: no frame handler bounds")?;
    let mut pushes: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .map(|(_, target)| target)
        .collect();
    pushes.sort_unstable();
    pushes.dedup();
    let found = pushes
        .into_iter()
        .filter_map(|push| match starts(image, image.call_refs(push))[..] {
            [one, other] if one == frame => Some(other),
            [one, other] if other == frame => Some(one),
            _ => None,
        })
        .filter(|&other| starts(image, image.callers(other)) == [session_loop])
        .collect();
    unique(found, "gateway: session tick")
}

// The deadline is the leaf the loop calls that weighs every deadline the tick compares the time with.
fn deadline_of(image: &Image, session_loop: usize, tick: usize) -> Result<usize, String> {
    let (start, end) = image.function_at(tick).ok_or("gateway: no tick bounds")?;
    let stack = [Register::RSP, Register::RBP];
    let mut compared: Vec<u64> = image
        .instructions(start, end - start)
        .unwrap_or_default()
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Cmp
                && ins.op0_kind() == OpKind::Register
                && ins.op1_kind() == OpKind::Memory
                && !stack.contains(&ins.memory_base())
        })
        .map(|ins| ins.memory_displacement64())
        .collect();
    compared.sort_unstable();
    compared.dedup();
    if compared.is_empty() {
        return Err("gateway: the tick compares no deadline".to_owned());
    }
    let mut leaves = calls(image, session_loop);
    leaves.sort_unstable();
    leaves.dedup();
    let found = leaves
        .into_iter()
        .filter(|&leaf| leaf != tick && image.function_at(leaf).is_some() && calls(image, leaf).is_empty())
        .filter(|&leaf| {
            let (start, end) = image.function_at(leaf).unwrap_or((leaf, leaf));
            let body = image.instructions(start, end - start).unwrap_or_default();
            compared.iter().all(|&offset| {
                body.iter().any(|ins| {
                    (ins.op_kinds().any(|kind| kind == OpKind::Memory) && ins.memory_displacement64() == offset)
                        || ins.op_kinds().any(|kind| kind == OpKind::Immediate32)
                            && u64::from(ins.immediate32()) == offset
                })
            })
        })
        .collect();
    unique(found, "gateway: session deadline")
}

struct Wake {
    tick: usize,
    deadline: usize,
}

fn wake(image: &Image, frame: usize) -> Result<Wake, String> {
    let session_loop = session_loop(image, frame)?;
    let tick = tick_of(image, frame, session_loop)?;
    let deadline = deadline_of(image, session_loop, tick)?;
    // The deadline indexes its own stack, which the argument reader cannot follow. It is a leaf of the session only.
    arguments::forwards(image, tick, 3).map_err(|refusal| refusal.describe("gateway: tick"))?;
    Ok(Wake { tick, deadline })
}

fn install_wake(image: &Image, frame: usize) -> Result<usize, String> {
    let Wake { tick, deadline } = wake(image, frame)?;
    // SAFETY: tick starts the session's timer tick, which takes the event list, the session and the time.
    unsafe { Hook::install(tick, &TICK, self::tick as Tick) }.map_err(|err| format!("tick hook failed: {err}"))?;
    // SAFETY: deadline starts the session's next deadline, a Rust fn of the session returning Option<u64>.
    unsafe { Hook::install(deadline, &DEADLINE, self::deadline as Deadline) }
        .map_err(|err| format!("deadline hook failed: {err}"))?;
    Ok(tick)
}

pub fn install(image: &Image) -> String {
    let target = match frame(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the frame handler and the detour matches its ABI.
    match unsafe { Hook::install(target, &TRAMPOLINE, detour) } {
        Ok(_) => {
            gateway::enable_local();
            match install_wake(image, target) {
                Ok(tick) => format!(
                    "gateway: hooked at {target:#x}, local events land within {LOCAL_WAKE} ms (tick at {tick:#x})"
                ),
                Err(err) => format!("gateway: hooked at {target:#x}, local events wait for the next frame: {err}"),
            }
        }
        Err(err) => format!("gateway: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_frame_handler() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let frame = super::frame(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "gateway").address("frame_handler", frame);
        }
    }

    #[test]
    fn locates_the_session_tick_and_deadline() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let frame = super::frame(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            let wake = super::wake(&image, frame).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            let mut pins = Pins::open(&image, "gateway_wake");
            pins.address("tick", wake.tick);
            pins.address("deadline", wake.deadline);
        }
    }
}
