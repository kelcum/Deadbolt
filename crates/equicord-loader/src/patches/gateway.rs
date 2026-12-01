// Phoenix's gateway session hands every inflated frame to one function. The frame
// is {ptr, len}, or {null, &Vec {cap, ptr, len}}. The slice form is only borrowed.

use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::api::gateway;
use crate::log;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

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
    let locations = image.location(b"ser.rs", 678, 42);
    let mut found: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .filter_map(|(_, target)| image.function_bounds(target).filter(|&(from, _)| from == target))
        .filter(|&(from, to)| {
            let body = Image::new(from, to - from);
            locations.iter().any(|&at| !body.lea_refs(at).is_empty())
        })
        .map(|(from, _)| from)
        .collect();
    found.sort_unstable();
    found.dedup();
    let [target] = found[..] else {
        return Err(format!("gateway: frame handler not unique ({} matches)", found.len()));
    };
    Ok(target)
}

pub fn install(image: &Image) -> String {
    let target = match frame(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the frame handler and the detour matches its ABI.
    match unsafe { Hook::install(target, detour as *const () as usize) } {
        Ok(hook) => {
            TRAMPOLINE.store(hook.trampoline(), Ordering::Release);
            format!("gateway: hooked at {target:#x}")
        }
        Err(err) => format!("gateway: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;

    #[test]
    fn locates_the_frame_handler() {
        for (variable, expected) in [("EQUICORD_TEST_PE", 0xb458fe0), ("EQUICORD_TEST_ELF", 0x177b5670)] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(
                super::frame(&image).map(|at| at - image.base),
                Ok(expected),
                "{variable}"
            );
        }
    }
}
