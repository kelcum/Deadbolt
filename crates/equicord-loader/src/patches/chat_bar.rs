// Phoenix's chat input builds the buttons at its end as one Div, and adds the sticker button
// in a builder of its own that takes that Div and returns it. The hook adds the plugins'
// buttons after it. See docs/re/chat-buttons.md.

use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::api::chat_bar;
use crate::components::gpui::{self, Div, Gpui};
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

const STICKER_LABEL: &[u8] = b"Open sticker pickerSTICKER_BUTTON_LABEL";
const ARGUMENTS: usize = 4;

static TRAMPOLINE: Trampoline<Sticker> = Trampoline::new();

type Sticker = extern "C-unwind" fn(*mut Div, *mut Div, usize, usize) -> *mut Div;

fn locate(image: &Image) -> Result<usize, String> {
    let (start, _) = unique(
        image
            .string_refs(STICKER_LABEL)
            .into_iter()
            .filter_map(|site| image.function_bounds(site))
            .collect(),
        "chat bar: sticker button",
    )?;
    Ok(start)
}

extern "C-unwind" fn detour(out: *mut Div, row: *mut Div, state: usize, closure: usize) -> *mut Div {
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    original(out, row, state, closure);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let buttons = chat_bar::buttons();
        if buttons.is_empty() || gpui::readiness().is_err() {
            return;
        }
        let g = Gpui;
        // SAFETY: the builder wrote the row to out, and the row moves through our builders back into it.
        let mut row = unsafe { out.read_unaligned() };
        for button in &buttons {
            row = g.icon_button(
                row,
                button.key,
                &button.icon,
                button.tooltip,
                button.active,
                chat_bar::clicked,
            );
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
        return refusal.describe("chat bar: sticker button");
    }
    // SAFETY: at starts the sticker button builder, the only function that loads its label, and the detour
    // forwards its four arguments.
    match unsafe { Hook::install(at, &TRAMPOLINE, detour) } {
        Ok(_) => format!("chat bar: hooked at {at:#x}"),
        Err(err) => format!("chat bar: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_sticker_button_builder() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let at = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "chat_bar").address("sticker_button", at);
        }
    }

    #[test]
    fn the_sticker_button_builder_reads_four_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let at = super::locate(&image).unwrap();
        assert_eq!(crate::utils::arguments::count(&image, at), Ok(super::ARGUMENTS));
    }
}
