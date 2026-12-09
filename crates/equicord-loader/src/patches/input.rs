// Every input event of every window goes through GPUI's Window::dispatch_event, which names
// its event kinds for the profiler. See docs/re/input.md.

use core::ffi::c_void;

use crate::api::keybinds::{self, Kind, Modifiers};
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

static TRAMPOLINE: Trampoline<Dispatch> = Trampoline::new();

// (propagate, default_prevented), returned in two registers like Phoenix's own.
type Dispatch = extern "Rust" fn(*mut c_void, *mut u8, *mut c_void) -> (bool, bool);

// PlatformInput starts with its kind as a u32: 7 key_down, 8 key_up, 9 modifiers_changed,
// 10 mouse_down, 11 mouse_up. Modifiers are four bools: ctrl, alt, shift, platform.
const KEY_DOWN: u32 = 7;
const KEY_UP: u32 = 8;
const MODIFIERS_CHANGED: u32 = 9;
const MOUSE_DOWN: u32 = 10;
const MOUSE_UP: u32 = 11;
// The key's String (cap, ptr, len) in a key event.
const KEY: usize = 0x08;
const KEY_MODIFIERS: usize = 0x38;
const IS_HELD: usize = 0x40;
const CHANGED_MODIFIERS: usize = 0x04;
const MOUSE_MODIFIERS: usize = 0x19;
const KEY_LIMIT: usize = 32;

extern "Rust" fn detour(window: *mut c_void, event: *mut u8, cx: *mut c_void) -> (bool, bool) {
    // SAFETY: Phoenix passes the PlatformInput it moves into dispatch_event, alive until it returns.
    let prevent = std::panic::catch_unwind(|| unsafe { seen(event) }).unwrap_or(false);
    if prevent {
        // Not dispatched, so the event's key strings are never freed. The platform layer takes
        // default_prevented as handled and does not turn the key into text.
        return (false, true);
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    original(window, event, cx)
}

// True when a keybind keeps this key down from Phoenix.
unsafe fn seen(event: *const u8) -> bool {
    // SAFETY: every offset read is inside the variant the kind names.
    let byte = |at: usize| unsafe { event.add(at).read() } != 0;
    let modifiers = |at: usize| Modifiers {
        ctrl: byte(at),
        alt: byte(at + 1),
        shift: byte(at + 2),
        meta: byte(at + 3),
    };
    // SAFETY: as above.
    let kind = unsafe { event.cast::<u32>().read() };
    match kind {
        KEY_DOWN | KEY_UP => {
            // SAFETY: the key is a String, its pointer and length after its capacity.
            let (pointer, len) = unsafe {
                (
                    event.add(KEY + 8).cast::<*const u8>().read(),
                    event.add(KEY + 16).cast::<usize>().read(),
                )
            };
            if pointer.is_null() || len == 0 || len > KEY_LIMIT {
                return false;
            }
            // SAFETY: as above.
            let Ok(key) = core::str::from_utf8(unsafe { core::slice::from_raw_parts(pointer, len) }) else {
                return false;
            };
            let state = match kind {
                KEY_DOWN => Kind::Down { repeat: byte(IS_HELD) },
                _ => Kind::Up,
            };
            keybinds::key(state, key, modifiers(KEY_MODIFIERS)) && kind == KEY_DOWN
        }
        MODIFIERS_CHANGED => {
            keybinds::modifiers_changed(modifiers(CHANGED_MODIFIERS));
            false
        }
        MOUSE_DOWN | MOUSE_UP => {
            keybinds::modifiers_changed(modifiers(MOUSE_MODIFIERS));
            false
        }
        _ => false,
    }
}

// The kind names table starts with "key_down", "key_up" and "modifiers_changed", and only
// dispatch_event loads it.
fn locate(image: &Image) -> Result<usize, String> {
    let names = |table: usize, at: usize, name: &[u8]| {
        image
            .read_usize(table + at * size_of::<usize>())
            .and_then(|pointer| image.read(pointer, name.len()))
            == Some(name)
    };
    let tables: Vec<usize> = image
        .find(b"key_down")
        .into_iter()
        .flat_map(|name| image.pointer_refs(name))
        .filter(|&table| names(table, 1, b"key_up") && names(table, 2, b"modifiers_changed"))
        .collect();
    let functions: Vec<usize> = tables
        .iter()
        .flat_map(|&table| image.lea_refs(table))
        .filter_map(|site| image.function_start(site))
        .collect();
    unique(functions, "dispatch_event")
}

pub fn install(image: &Image) -> String {
    let target = match locate(image) {
        Ok(target) => target,
        Err(err) => return format!("input: {err}"),
    };
    // SAFETY: target starts Window::dispatch_event(&mut Window, PlatformInput, &mut App), whose
    // pair return the detour's (bool, bool) matches.
    match unsafe { Hook::install(target, &TRAMPOLINE, detour) } {
        Ok(_) => format!("input: hooked at {target:#x}"),
        Err(err) => format!("input: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_dispatch_event() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "input").address("dispatch_event", found);
        }
    }
}
