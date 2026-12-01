// Every typing indicator Phoenix sends starts in one function, which returns
// nothing. Returning early is the same exit its throttle takes. See docs/re/typing.md.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value;

use crate::plugins::natives;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static SILENT: AtomicBool = AtomicBool::new(false);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);

type Entry = extern "C-unwind" fn(usize, u64, *const u8, usize, usize);

extern "C-unwind" fn detour(handle: usize, channel: u64, text: *const u8, len: usize, flag: usize) {
    if SILENT.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: Entry = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(handle, channel, text, len, flag);
}

fn entry(image: &Image) -> Result<usize, String> {
    let found: Vec<usize> = image
        .location(b"typing.rs", 81, 14)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [lea] = found.as_slice() else {
        return Err(format!("typing: entry not unique ({} matches)", found.len()));
    };
    image
        .function_start(*lea)
        .ok_or_else(|| format!("typing: no function around {lea:#x}"))
}

pub fn install(image: &Image) -> String {
    let target = match entry(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the function that spawns the typing.rs:81 task, and
    // the detour matches its ABI.
    match unsafe { Hook::install(target, detour as *const () as usize) } {
        Ok(hook) => {
            TRAMPOLINE.store(hook.trampoline(), Ordering::Release);
            natives::register("setSilentTyping", |args| {
                let enabled = args[0].as_bool().ok_or("expected a boolean")?;
                SILENT.store(enabled, Ordering::Relaxed);
                Ok(Value::Null)
            });
            format!("typing: hooked at {target:#x}")
        }
        Err(err) => format!("typing: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;

    #[test]
    fn locates_the_entry() {
        for (variable, expected) in [("EQUICORD_TEST_PE", 0x7061400), ("EQUICORD_TEST_ELF", 0x16c5fa10)] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(
                super::entry(&image).map(|at| at - image.base),
                Ok(expected),
                "{variable}"
            );
        }
    }
}
