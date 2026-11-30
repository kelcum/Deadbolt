// Every typing indicator Phoenix sends starts in one function, which returns
// nothing. Returning early is the same exit its throttle takes. See docs/re/typing.md.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value;

use crate::plugins::natives;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

const ENTRY: &str = "55 41 57 41 56 41 55 41 54 56 57 53 48 81 EC E8 02 00 00 48 8D AC 24 80 00 00 00 \
    48 C7 85 60 02 00 00 FE FF FF FF 4C 89 CB 4D 89 C6 48 89 D7 48 89 CE 48 89 95 40 02 00 00";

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

pub fn install(image: &Image) -> String {
    let (bytes, mask): (Vec<u8>, Vec<bool>) = ENTRY
        .split_whitespace()
        .map(|byte| u8::from_str_radix(byte, 16).map_or((0, false), |byte| (byte, true)))
        .unzip();
    let found = image.code().map(|code| code.find_masked(&bytes, &mask)).unwrap_or_default();
    let [target] = found.as_slice() else {
        return format!("typing: entry not unique ({} matches)", found.len());
    };
    // SAFETY: the signature starts at the entry, its first 19 bytes are whole
    // instructions without rip relative operands, and the detour matches its ABI.
    match unsafe { Hook::install(*target, detour as *const () as usize) } {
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
