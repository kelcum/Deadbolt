// Phoenix builds the body of the profile popout in one function that returns it as an element,
// and the about section of the full profile in another that returns a Div. Both get the same
// card. The hooks add the badges and sections plugins answered at their end. See
// docs/re/profile-sections.md.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Register};

use crate::api::profiles::{self, Click, Rendered, Shown, Surface};
use crate::components::gpui::{self, Div, Gpui, Variant};
use crate::utils::arguments;
use crate::utils::hook::{Hook, Planned, Trampoline};
use crate::utils::image::{unique, Arch, Image};

const ABOUT_ARGUMENTS: usize = 5;
const POPOUT_ARGUMENTS: usize = 5;
const ICON: [f32; 4] = [0.0, 0.0, 0.6, 1.0];

static ABOUT: Trampoline<About> = Trampoline::new();
static POPOUT: Trampoline<Popout> = Trampoline::new();
static LAYOUT: OnceLock<Layout> = OnceLock::new();

type About = extern "C-unwind" fn(*mut Div, usize, usize, usize, usize) -> *mut Div;
type Popout = extern "C-unwind" fn(*mut [u64; 4], usize, usize, usize, usize) -> *mut [u64; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    popout: usize,
    about: usize,
    // The card keeps its guild as an Option (tag, id) at its start and the user id here.
    user: usize,
}

fn code(image: &Image, (start, end): (usize, usize)) -> Vec<Instruction> {
    image.instructions(start, end - start).unwrap_or_default()
}

fn function_using(image: &Image, needle: &[u8], name: &str) -> Result<(usize, usize), String> {
    let mut found: Vec<_> = image
        .string_refs(needle)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    found.dedup();
    unique(found, name)
}

fn plain_load(ins: &Instruction) -> Option<(Register, usize)> {
    (ins.code() == Code::Mov_r64_rm64
        && ins.memory_index() == Register::None
        && !matches!(ins.memory_base(), Register::RIP | Register::RSP | Register::RBP))
    .then(|| (ins.memory_base(), ins.memory_displacement64() as usize))
}

// The card footer hands the user id and the card's guild to its message box: three loads from the card in a row.
fn user_offset(image: &Image) -> Result<usize, String> {
    let footer = function_using(image, b"prof-footer-view-full", "profiles: card footer")?;
    let mut offsets: Vec<usize> = code(image, footer)
        .windows(3)
        .filter_map(|loads| {
            let [(card, user), (tag_base, 0), (id_base, 8)] =
                [plain_load(&loads[0])?, plain_load(&loads[1])?, plain_load(&loads[2])?]
            else {
                return None;
            };
            (user >= 0x100 && card == tag_base && card == id_base).then_some(user)
        })
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    unique(offsets, "profiles: user id in the card")
}

fn locate(image: &Image) -> Result<Layout, String> {
    if matches!(image.arch, Arch::Arm64) {
        return Err("profiles: arm64 is not decoded".to_owned());
    }
    let popout = function_using(image, b"profile_upsell.profile_popout", "profiles: popout body")?;
    let about = function_using(image, b"prof-add-connection", "profiles: about section")?;
    if !image
        .string_refs(b"prof-note")
        .into_iter()
        .any(|site| (about.0..about.1).contains(&site))
    {
        return Err("profiles: the about section has no note".to_owned());
    }
    Ok(Layout {
        popout: popout.0,
        about: about.0,
        user: user_offset(image)?,
    })
}

fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the callers only read fields the locator found in the card Phoenix is rendering.
    unsafe { (at as *const T).read_unaligned() }
}

fn on_click(id: &'static str) {
    if let Some(click) = Click::parse(id) {
        profiles::click(click);
    }
}

// Images need the App, which the raster builder takes from render_with_app.
fn build(g: &Gpui, app: usize, user: u64, rendered: &Rendered) -> Div {
    gpui::render_with_app(app as *mut core::ffi::c_void, || {
        let mut column = g.stack(12.0);
        if !rendered.badges.is_empty() {
            let mut row = g.style(g.gap(g.flex(g.div()), 4.0), |style| {
                style.align_items(gpui::AlignItems::Center)
            });
            for (index, badge) in rendered.badges.iter().enumerate() {
                if let Some(image) = &badge.image {
                    row = g.child(row, g.image(gpui::intern(image.clone()), 20.0));
                }
                if let Some(icon) = &badge.icon {
                    let color = badge.color.unwrap_or(ICON);
                    row = g.child(row, g.hover_icon(gpui::intern(icon.clone()), 16.0, color, color));
                }
                let Some(text) = &badge.text else {
                    continue;
                };
                let label = gpui::intern(text.clone());
                row = match (&badge.click, &badge.tooltip) {
                    (click, Some(tooltip)) => g.tooltip_button(
                        row,
                        gpui::intern(
                            click
                                .as_ref()
                                .map_or_else(|| format!("equicord-profile-tip:{user}:{index}"), Click::id),
                        ),
                        label,
                        Variant::Secondary,
                        gpui::intern(tooltip.clone()),
                        click.as_ref().map(|_| on_click as fn(&'static str)),
                    ),
                    (Some(click), None) => {
                        g.button_for(row, gpui::intern(click.id()), label, Variant::Secondary, on_click)
                    }
                    (None, None) => g.child(row, g.inline_text(label, 12.0, badge.color)),
                };
            }
            column = g.child(column, row);
        }
        for section in &rendered.sections {
            let mut block = g.stack(4.0);
            if let Some(title) = &section.title {
                block = g.child(block, g.inline_text(gpui::intern(title.clone()), 12.0, None));
            }
            for (line, color) in &section.lines {
                block = g.child(block, g.inline_text(gpui::intern(line.clone()), 14.0, *color));
            }
            if !section.buttons.is_empty() {
                let mut buttons = g.gap(g.flex(g.div()), 6.0);
                for (label, click) in &section.buttons {
                    buttons = g.button_for(
                        buttons,
                        gpui::intern(click.id()),
                        gpui::intern(label.clone()),
                        Variant::Secondary,
                        on_click,
                    );
                }
                block = g.child(block, buttons);
            }
            column = g.child(column, block);
        }
        column
    })
}

// The user the card shows and what plugins answered for it, once they have.
fn answered(card: usize) -> Option<(u64, std::sync::Arc<Rendered>)> {
    let layout = LAYOUT.get()?;
    if !profiles::active(Surface::Profile) || gpui::readiness().is_err() || card == 0 {
        return None;
    }
    let user = read::<u64>(card + layout.user);
    let guild = match read::<u64>(card) {
        1 => read::<u64>(card + 8),
        _ => 0,
    };
    let rendered = profiles::rendered(Shown {
        surface: Surface::Profile,
        user,
        guild,
    })?;
    (!rendered.sections.is_empty() || !rendered.badges.is_empty()).then_some((user, rendered))
}

// Both builders take their render Context last, whose first field is the App.
extern "C-unwind" fn about_detour(out: *mut Div, card: usize, a: usize, b: usize, cx: usize) -> *mut Div {
    // SAFETY: set before the entry is patched.
    let original = unsafe { ABOUT.original() };
    let result = original(out, card, a, b, cx);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let (user, rendered) = answered(card)?;
        let g = Gpui;
        // SAFETY: the about builder just wrote its Div to out, which the child call takes over and gives back.
        unsafe {
            let about = out.read_unaligned();
            let added = build(&g, read::<usize>(cx), user, &rendered);
            out.write_unaligned(g.child(about, added));
        }
        Some(())
    }));
    result
}

extern "C-unwind" fn popout_detour(out: *mut [u64; 4], card: usize, a: usize, b: usize, cx: usize) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original = unsafe { POPOUT.original() };
    let Some((user, rendered)) = catch_unwind(AssertUnwindSafe(|| answered(card))).ok().flatten() else {
        return original(out, card, a, b, cx);
    };
    let mut element = [0u64; 4];
    original(&mut element, card, a, b, cx);
    let g = Gpui;
    let column = g.push_any(g.flex_col(g.flex(g.div())), &mut element);
    let added = build(&g, read::<usize>(cx), user, &rendered);
    g.into_any(g.child(column, added), out.cast());
    out
}

pub fn install(image: &Image) -> String {
    let layout = match locate(image) {
        Ok(layout) => layout,
        Err(err) => return err,
    };
    if let Err(refusal) = arguments::forwards(image, layout.popout, POPOUT_ARGUMENTS) {
        return refusal.describe("profiles: popout body");
    }
    if let Err(refusal) = arguments::forwards(image, layout.about, ABOUT_ARGUMENTS) {
        return refusal.describe("profiles: about section");
    }
    let _ = LAYOUT.set(layout);
    let (popout, about) = (layout.popout, layout.about);
    // SAFETY: both start the builders found by their strings, and the detours forward all their arguments.
    match unsafe {
        Hook::install_all(&[
            Planned::new(popout, &POPOUT, popout_detour),
            Planned::new(about, &ABOUT, about_detour),
        ])
    } {
        Ok(()) => format!(
            "profiles: popout at {popout:#x}, full profile at {about:#x}, user at card {:#x}",
            layout.user
        ),
        Err((target, err)) => format!("profiles: hook at {target:#x} failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::image::Arch;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_the_profile_builders_and_the_card_user() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "profiles");
            if matches!(image.arch, Arch::Arm64) {
                let about = super::function_using(&image, b"prof-add-connection", "about")
                    .unwrap_or_else(|err| panic!("{variable}: {err}"));
                pins.address("about", about.0);
                continue;
            }
            let layout = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("popout", layout.popout);
            pins.address("about", layout.about);
            pins.pin("card_user_offset", Offset(layout.user));
        }
    }

    #[test]
    fn the_builders_read_their_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let layout = super::locate(&image).unwrap();
        assert_eq!(
            crate::utils::arguments::count(&image, layout.popout),
            Ok(super::POPOUT_ARGUMENTS)
        );
        assert_eq!(
            crate::utils::arguments::count(&image, layout.about),
            Ok(super::ABOUT_ARGUMENTS)
        );
    }
}
