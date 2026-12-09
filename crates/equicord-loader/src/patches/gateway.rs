// Phoenix's gateway session hands every inflated frame to one function. The frame
// is {ptr, len}, or {null, &Vec {cap, ptr, len}}. The slice form is only borrowed.

use std::panic::catch_unwind;

use discord_types::shared::gateway::ETF_VERSION;

use crate::api::gateway;
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

type Handle = extern "C-unwind" fn(*mut u8, *mut u8, *const [usize; 2], u64, u8, *mut u8) -> *mut u8;
const ARGUMENTS: usize = 6;

static TRAMPOLINE: Trampoline<Handle> = Trampoline::new();
static ETF_SEEN: crate::LogOnce = crate::LogOnce::new();
static LOCAL_REFUSED: crate::LogOnce = crate::LogOnce::new();
// The handler's errors are 0x8000000000000000 and up, with the kind in the low byte.
const ERROR: u64 = 1 << 63;

// Phoenix panics may unwind through here.
extern "C-unwind" fn detour(
    out: *mut u8,
    session: *mut u8,
    frame: *const [usize; 2],
    now: u64,
    compressed: u8,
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
        ETF_SEEN.log(|| "gateway: this session uses ETF, plugins will not see its events".to_owned());
    }
    let result = handle(out, session, frame, bytes, now, compressed, events);
    // Local events ride on the real frame: Phoenix takes them in on the same
    // thread, right after it, into the same event list.
    let local = catch_unwind(gateway::local_frames).unwrap_or_default();
    for bytes in local.iter().filter(|_| !etf) {
        let mut scratch = [0u64; 4];
        let frame = [bytes.as_ptr() as usize, bytes.len()];
        handle(
            scratch.as_mut_ptr().cast(),
            session,
            &frame,
            bytes,
            now,
            compressed,
            events,
        );
        if scratch[0] & !0xff == ERROR {
            LOCAL_REFUSED.log(|| format!("gateway: Phoenix refused a local event (status {:#x})", scratch[0]));
        }
    }
    result
}

fn handle(
    out: *mut u8,
    session: *mut u8,
    frame: *const [usize; 2],
    bytes: &[u8],
    now: u64,
    compressed: u8,
    events: *mut u8,
) -> *mut u8 {
    // SAFETY: installed while the process is still starting, before any session exists.
    let original = unsafe { TRAMPOLINE.original() };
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

pub fn install(image: &Image) -> String {
    let target = match frame(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the frame handler and the detour matches its ABI.
    match unsafe { Hook::install(target, &TRAMPOLINE, detour) } {
        Ok(_) => {
            gateway::enable_local();
            format!("gateway: hooked at {target:#x}")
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
}
