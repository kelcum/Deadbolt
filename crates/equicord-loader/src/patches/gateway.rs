// Phoenix's gateway session hands every inflated frame to one function. The frame
// is {ptr, len}, or {null, &Vec {cap, ptr, len}}. The slice form is only borrowed.

use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::api::gateway;
use crate::log;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg(windows)]
const FRAME: &str = "55 41 57 41 56 41 55 41 54 56 57 53 48 81 EC ? ? ? ? 48 8D AC 24 80 00 00 00 48 C7 85 ? ? ? ? \
    FE FF FF FF 4C 89 CF 49 89 D4 49 89 CE 48 8B 82 38 04 00 00 48 89 85 ? ? ? ? 48 C7 82 38 04 00 00 00 00 00 00";
#[cfg(target_os = "linux")]
const FRAME: &str = "55 41 57 41 56 41 55 41 54 53 48 81 EC ? ? ? ? 4C 89 8C 24 ? ? ? ? 44 89 84 24 ? ? ? ? \
    48 89 8C 24 ? ? ? ? 48 89 D3 49 89 F4 48 89 FD 48 8B 86 38 04 00 00";

type Handle = extern "C-unwind" fn(*mut u8, *mut u8, *const [usize; 2], u64, u8, *mut u8) -> *mut u8;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static ETF_SEEN: AtomicBool = AtomicBool::new(false);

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
        if len == 0 { &[] } else { std::slice::from_raw_parts(ptr as *const u8, len) }
    };
    if bytes.first() == Some(&0x83) && !ETF_SEEN.swap(true, Ordering::Relaxed) {
        log("gateway: this session uses ETF, plugins will not see its events");
    }
    let Some(dispatch) = catch_unwind(|| gateway::inbound(bytes)).ok().flatten() else {
        return original(out, session, frame, now, compressed, events);
    };
    let result = match &dispatch.frame {
        Some(bytes) => {
            let frame = [bytes.as_ptr() as usize, bytes.len()];
            original(out, session, &frame, now, compressed, events)
        }
        None => original(out, session, frame, now, compressed, events),
    };
    let _ = catch_unwind(std::panic::AssertUnwindSafe(|| dispatch.finish()));
    result
}

pub fn install(image: &Image) -> String {
    let (bytes, mask): (Vec<u8>, Vec<bool>) = FRAME
        .split_whitespace()
        .map(|byte| u8::from_str_radix(byte, 16).map_or((0, false), |byte| (byte, true)))
        .unzip();
    let found = image.find_masked(&bytes, &mask);
    let [target] = found.as_slice() else {
        return format!("gateway: frame handler not unique ({} matches)", found.len());
    };
    // SAFETY: the signature starts at the entry and the detour matches its ABI.
    match unsafe { Hook::install(*target, detour as *const () as usize) } {
        Ok(hook) => {
            TRAMPOLINE.store(hook.trampoline(), Ordering::Release);
            format!("gateway: hooked at {target:#x}")
        }
        Err(err) => format!("gateway: hook failed: {err}"),
    }
}
