// The user area at the bottom of the sidebar is one GPUI Div ("user-panels-host") that stacks
// leyline cards: the voice panel, the account row with mute, deafen and settings, and others.
// The cards are leyline trees whose buttons carry Phoenix's own handlers, so the plugins' buttons
// go in a row of Mana buttons added to the host. The last child Phoenix adds goes through a
// function of its own, which the hook wraps. See docs/re/chrome.md.

use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::api::chrome::{self, Bar};
use crate::components::gpui::{self, Align, AlignItems, Div, Gpui};
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

const HOST: &[u8] = b"user-panels-host";
const ARGUMENTS: usize = 3;

static TRAMPOLINE: Trampoline<LastChild> = Trampoline::new();

type LastChild = extern "C-unwind" fn(*mut Div, *mut Div, usize) -> *mut Div;

fn locate(image: &Image) -> Result<usize, String> {
    let site = unique(image.string_refs(HOST), "user area: host id")?;
    let (_, end) = image
        .function_bounds(site)
        .ok_or("user area: no function around the host id")?;
    image
        .calls_in(site, end)
        .into_iter()
        .rev()
        .find(|&(call, target)| image.callers(target) == [call])
        .map(|(_, target)| target)
        .ok_or_else(|| "user area: no call after the host id has a caller of its own".to_owned())
}

extern "C-unwind" fn detour(out: *mut Div, host: *mut Div, child: usize) -> *mut Div {
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    original(out, host, child);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let buttons = chrome::buttons(Bar::UserArea);
        if buttons.is_empty() || gpui::readiness().is_err() {
            return;
        }
        let g = Gpui;
        let mut row = g.style(g.gap(g.flex(g.div()), 4.0), |style| {
            style.align_items(AlignItems::Center);
            style.justify_content(Align::Center);
            style.px::<4>(style.layout.padding, 4.0);
        });
        for button in &buttons {
            if let Some(icon) = &button.icon {
                row = g.icon_button(row, button.key, icon, button.tooltip, button.active, chrome::clicked);
            }
        }
        // SAFETY: the original wrote the host to out, and it moves through our builder back into it.
        let host = unsafe { out.read_unaligned() };
        // SAFETY: out is the Div the caller gave for the host.
        unsafe { out.write_unaligned(g.child(host, row)) };
    }));
    out
}

pub fn install(image: &Image) -> String {
    let at = match locate(image) {
        Ok(at) => at,
        Err(err) => return err,
    };
    if let Err(refusal) = arguments::forwards(image, at, ARGUMENTS) {
        return refusal.describe("user area: last child");
    }
    // SAFETY: at is the function with one caller that adds the user area host's last child. It takes the host
    // Div and returns it in its first argument, and the detour forwards its three arguments.
    match unsafe { Hook::install(at, &TRAMPOLINE, detour) } {
        Ok(_) => format!("user area: hooked at {at:#x}"),
        Err(err) => format!("user area: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_user_area_last_child() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let at = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "user_area").address("last_child", at);
        }
    }

    #[test]
    fn the_user_area_last_child_forwards_its_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let at = super::locate(&image).unwrap();
        assert_eq!(crate::utils::arguments::forwards(&image, at, super::ARGUMENTS), Ok(()));
    }
}
