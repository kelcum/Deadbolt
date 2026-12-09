// Every member list row builds its name through one function (discord-desktop-channel-members-view),
// which takes the user id and borrows the name the row shows. The hook lends it the name with
// what plugins answered after it. See docs/re/member-list.md.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use crate::api::actions;
use crate::api::profiles::{self, Shown, Surface};
use crate::components::gpui::SharedString;
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Arch, Image};

const ARGUMENTS: usize = 6;
const KEPT_NAMES: usize = 4096;
// SharedString tags: below STATIC the text is inline with the tag as its length.
const STATIC: u8 = 0x18;
const ARC: u8 = 0x19;

static NAME: Trampoline<Name> = Trampoline::new();
static NAMES: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);

type Name = extern "C-unwind" fn(u64, *mut SharedString, usize, usize, usize, usize) -> usize;

fn locate(image: &Image) -> Result<usize, String> {
    if matches!(image.arch, Arch::Arm64) {
        return Err("member list: arm64 is not decoded".to_owned());
    }
    let mut found: Vec<_> = image
        .string_refs(b"member-role-name-gradient")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    found.dedup();
    unique(found, "member list: name builder")
}

fn text(name: *const SharedString) -> Option<String> {
    // SAFETY: the row lends a SharedString for the call, and its tag says where the bytes are.
    unsafe {
        let raw = name.cast::<u8>();
        let (bytes, len) = match raw.read() {
            tag if tag < STATIC => (raw.add(1), usize::from(tag)),
            STATIC => (
                raw.add(8).cast::<*const u8>().read_unaligned(),
                raw.add(16).cast::<usize>().read_unaligned(),
            ),
            ARC => (
                raw.add(8).cast::<*const u8>().read_unaligned().add(16),
                raw.add(16).cast::<usize>().read_unaligned(),
            ),
            _ => return None,
        };
        if bytes.is_null() || len > 1 << 10 {
            return None;
        }
        Some(String::from_utf8_lossy(std::slice::from_raw_parts(bytes, len)).into_owned())
    }
}

fn kept(name: String) -> Option<&'static str> {
    let mut names = NAMES.try_lock().ok()?;
    let names = names.get_or_insert_default();
    if let Some(&kept) = names.get(&name) {
        return Some(kept);
    }
    if names.len() >= KEPT_NAMES {
        return None;
    }
    let kept: &'static str = Box::leak(name.clone().into_boxed_str());
    names.insert(name, kept);
    Some(kept)
}

fn renamed(user: u64, name: *const SharedString) -> Option<&'static str> {
    if !profiles::active(Surface::Member) || user < 1 << 32 || name.is_null() {
        return None;
    }
    let rendered = profiles::rendered(Shown {
        surface: Surface::Member,
        user,
        guild: actions::guild(),
    })?;
    if rendered.decorations.is_empty() {
        return None;
    }
    let mut shown = text(name)?;
    for part in &rendered.decorations {
        shown.push(' ');
        shown.push_str(part);
    }
    kept(shown)
}

extern "C-unwind" fn detour(user: u64, name: *mut SharedString, looks: usize, a: usize, b: usize, c: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original = unsafe { NAME.original() };
    let Some(shown) = catch_unwind(AssertUnwindSafe(|| renamed(user, name))).ok().flatten() else {
        return original(user, name, looks, a, b, c);
    };
    // SAFETY: the row lends its name for the call and only clones it. It gets its own back before this returns,
    // and ours is a &'static str, which Phoenix never frees.
    unsafe {
        let own = name.read();
        name.write(SharedString::new(shown));
        let out = original(user, name, looks, a, b, c);
        name.write(own);
        out
    }
}

pub fn install(image: &Image) -> String {
    let at = match locate(image) {
        Ok(at) => at,
        Err(err) => return err,
    };
    if let Err(refusal) = arguments::forwards(image, at, ARGUMENTS) {
        return refusal.describe("member list: name builder");
    }
    // SAFETY: at starts the name builder found by its element id, and the detour forwards all six arguments.
    match unsafe { Hook::install(at, &NAME, detour) } {
        Ok(_) => format!("member list: hooked at {at:#x}"),
        Err(err) => format!("member list: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::image::Arch;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_member_name_builder() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            if matches!(image.arch, Arch::Arm64) {
                continue;
            }
            let mut pins = Pins::open(&image, "member_list");
            let at = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("name_builder", at);
        }
    }

    #[test]
    fn the_name_builder_reads_six_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let at = super::locate(&image).unwrap();
        assert_eq!(crate::utils::arguments::count(&image, at), Ok(super::ARGUMENTS));
    }
}
