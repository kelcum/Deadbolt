// The channel header's toolbar is one Div that Phoenix threads through a builder per button.
// The member list toggle's builder takes the row and returns it, and runs on every frame the
// toolbar is built, also when the toggle is hidden. The hook adds the plugins' buttons after it.
// See docs/re/chrome.md.

use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::api::chrome::{self, Bar};
use crate::components::gpui::{self, Div, Gpui};
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

const SHOW: &[u8] = b"Show Member List";
const HIDE: &[u8] = b"Hide Member List";
const ARGUMENTS: usize = 4;

static TRAMPOLINE: Trampoline<Members> = Trampoline::new();

type Members = extern "C-unwind" fn(*mut Div, *mut Div, usize, usize) -> *mut Div;

fn locate(image: &Image) -> Result<usize, String> {
    let functions = |label| {
        image
            .string_refs(label)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect::<Vec<_>>()
    };
    let hide = functions(HIDE);
    let mut both = functions(SHOW);
    both.retain(|start| hide.contains(start));
    unique(both, "header bar: member list button")
}

extern "C-unwind" fn detour(out: *mut Div, row: *mut Div, state: usize, closure: usize) -> *mut Div {
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    original(out, row, state, closure);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let buttons = chrome::buttons(Bar::Header);
        if buttons.is_empty() || gpui::readiness().is_err() {
            return;
        }
        let g = Gpui;
        // SAFETY: the builder wrote the row to out, and the row moves through our builders back into it.
        let mut row = unsafe { out.read_unaligned() };
        for button in &buttons {
            if let Some(icon) = &button.icon {
                row = g.icon_button(row, button.key, icon, button.tooltip, button.active, chrome::clicked);
            }
        }
        // SAFETY: out is the Div the caller gave for the row.
        unsafe { out.write_unaligned(row) };
    }));
    out
}

pub fn install(image: &Image) -> String {
    let at = match locate(image) {
        Ok(at) => at,
        Err(err) => return err,
    };
    if let Err(refusal) = arguments::forwards(image, at, ARGUMENTS) {
        return refusal.describe("header bar: member list button");
    }
    // SAFETY: at starts the member list button's builder, the only function that loads both of its labels, and
    // the detour forwards its four arguments.
    match unsafe { Hook::install(at, &TRAMPOLINE, detour) } {
        Ok(_) => format!("header bar: hooked at {at:#x}"),
        Err(err) => format!("header bar: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_member_list_button_builder() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let at = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "header_bar").address("member_list_button", at);
        }
    }

    #[test]
    fn the_member_list_button_builder_forwards_its_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let at = super::locate(&image).unwrap();
        assert_eq!(crate::utils::arguments::forwards(&image, at, super::ARGUMENTS), Ok(()));
    }
}
