// Appends Equicord's version line to Phoenix's settings sidebar footer right below
// Phoenix's own version row and above the legal links row.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::SharedString;
use crate::components::gpui::{self, Div, Gpui};
use crate::patches::better_activities::{self, Child};
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image, Slots, Survivors, choose};
use crate::utils::ops::{Op, Target};

const MUTED: [f32; 4] = [2.0 / 3.0, 0.00943, 149.0 / 255.0, 1.0];

static FOOTER_CHILD: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn version_line() -> String {
    format_version_line(option_env!("EQUICORD_GIT_HASH"), cfg!(debug_assertions))
}

fn format_version_line(git_hash: Option<&str>, debug: bool) -> String {
    let hash = git_hash
        .map(str::trim)
        .filter(|hash| !hash.is_empty())
        .map_or("unknown", |hash| &hash[..hash.len().min(9)]);
    let kind = if debug { "Dev Build" } else { "Standalone" };
    format!("Deadbolt {hash} ({kind})")
}

fn called(image: &Image, target: Target) -> Option<usize> {
    match target {
        Target::Direct(at) => Some(at),
        Target::Slot(slot) => image.slot(slot, Slots::InImage),
        Target::Register(_) | Target::Memory(_) => None,
    }
}

pub(crate) fn locate(image: &Image) -> Result<(usize, usize), String> {
    let copy_fns = crate::patches::locate::functions_referencing(image, b"settings-footer-version-copy");
    let privacy_fns = crate::patches::locate::functions_referencing(image, b"settings-footer-privacy");
    let footer =
        choose(copy_fns.intersection(&privacy_fns).copied(), Survivors::One, Ok).named("settings sidebar footer")?;
    let (start, end) = image
        .function_bounds(footer)
        .ok_or("settings sidebar footer bounds missing")?;
    let formed = flow::addresses(image, start, end);
    let site = |needle: &[u8], name: &str| {
        let strings = image.find(needle);
        choose(
            formed
                .iter()
                .filter(|(_, target)| strings.contains(target))
                .map(|&(at, _)| at),
            Survivors::One,
            Ok,
        )
        .named(name)
    };
    let copy_at = site(b"settings-footer-version-copy", "settings-footer-version-copy")?;
    let privacy_at = site(b"settings-footer-privacy", "settings-footer-privacy")?;
    if copy_at >= privacy_at {
        return Err("settings footer version copy does not precede privacy link".to_owned());
    }

    let basics = gpui::locate::basics(image)?;
    let mut candidates = Vec::new();
    flow::walk::<()>(image, start, end, |insn, _| {
        if insn.at <= copy_at || insn.at >= privacy_at {
            return ControlFlow::Continue(());
        }
        let Op::Call(target) = insn.op else {
            return ControlFlow::Continue(());
        };
        let Some(callee) = called(image, target) else {
            return ControlFlow::Continue(());
        };
        let Some((c_start, c_end)) = image.function_bounds(callee).filter(|&(s, _)| s == callee) else {
            return ControlFlow::Continue(());
        };
        let Ok(calls) = gpui::locate::direct_calls(image, c_start, (c_end - c_start).min(0x180), true) else {
            return ControlFlow::Continue(());
        };
        let [_, append, ..] = calls[..] else {
            return ControlFlow::Continue(());
        };
        if gpui::surface_layers::appends_element(image, append, &basics)
            && gpui::surface_layers::returns_div(image, c_start, c_end)
        {
            candidates.push((insn.at, callee));
        }
        ControlFlow::Continue(())
    });

    let &(call_site, callee) = candidates
        .last()
        .ok_or("settings sidebar footer version append not found")?;
    let abi_arguments = if image.arm64 { 2 } else { 3 };
    arguments::forwards(image, callee, abi_arguments)
        .map_err(|err| err.describe("settings sidebar footer version append"))?;
    Ok((call_site, callee))
}

fn locate_row(image: &Image, push_element: usize) -> Result<(usize, usize), String> {
    let footer = choose(
        crate::patches::locate::functions_referencing(image, b"settings-footerversion-row"),
        Survivors::One,
        Ok,
    )
    .named("settings sidebar footer")?;
    let (start, end) = image
        .function_bounds(footer)
        .ok_or("settings sidebar footer bounds missing")?;
    let row = image.find(b"version-rowlinks");
    let links: Vec<usize> = row.iter().map(|at| at + b"version-row".len()).collect();
    let formed = flow::addresses(image, start, end);
    let only = |strings: &[usize], name: &str| {
        choose(
            formed
                .iter()
                .filter(|(_, target)| strings.contains(target))
                .map(|&(at, _)| at),
            Survivors::One,
            Ok,
        )
        .named(name)
    };
    let (row_at, links_at) = (only(&row, "version row")?, only(&links, "footer links")?);
    let builds = |at| image.callees(at, Callees::DIRECT_AND_SLOT_CALLS);
    let mut pushes = Vec::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if (row_at..links_at).contains(&insn.at)
            && let Op::Call(target) = insn.op
            && let Some(push) = called(image, target)
            && builds(push) == builds(push_element)
        {
            pushes.push((insn.at, push, state.argument(0), state.argument(1)));
        }
        ControlFlow::Continue(())
    });
    let &[(_, inner, ..), (site, push, Value::Returned(Some(footer)), Value::Returned(Some(row)))] = &pushes[..] else {
        return Err("settings footer does not push its version row".into());
    };
    if inner != push || row != push || footer == push {
        return Err("settings footer pushes something else than its version row".into());
    }
    arguments::forwards(image, push, 2).map_err(|err| err.describe("settings footer push"))?;
    Ok((site, push))
}

extern "C-unwind" fn footer_row_detour(footer: usize, row: usize) -> usize {
    // SAFETY: `FOOTER_CHILD` is Phoenix's verified push of one owned element into another.
    let original: extern "C-unwind" fn(usize, usize) -> usize =
        unsafe { std::mem::transmute(FOOTER_CHILD.load(Ordering::Acquire)) };
    let footer = original(footer, row);
    let Some(native) = better_activities::native().filter(|_| gpui::is_ready()) else {
        return footer;
    };
    // SAFETY: the footer and the line are owned elements, and each builder hands its element back.
    unsafe {
        let line = native.styled(native.line(0.0), |style| {
            style.px::<1>(style.layout.font_size, 12.0);
            style.put(style.layout.text_color, 1u32);
            style.put(style.layout.text_color + 4, MUTED);
        });
        let line = native.push(line, &Child::text(SharedString::owned(&version_line())));
        native.push_element(footer, line)
    }
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
extern "C-unwind" fn footer_child_entry() {
    core::arch::naked_asm!(
        "mov x2, x1", "mov x1, x0", "mov x0, x8",
        "b {detour}", detour = sym footer_child_detour,
    );
}

extern "C-unwind" fn footer_child_detour(out: *mut Div, parent: *mut Div, child: *mut Div) -> *mut Div {
    let target = FOOTER_CHILD.load(Ordering::Acquire);
    // SAFETY: `target` is Phoenix's verified `Div::child` taking `out`, `parent` and `child`.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        {
            let original: extern "C-unwind" fn(*mut Div, *mut Div, *mut Div) -> *mut Div = std::mem::transmute(target);
            original(out, parent, child);
        }
        #[cfg(target_arch = "aarch64")]
        {
            crate::utils::arm64::call_sret(target, out.cast(), [parent as usize, child as usize, 0, 0, 0, 0, 0, 0]);
        }
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if !gpui::is_ready() || out.is_null() {
            return;
        }
        let g = Gpui;
        let line = version_line();
        let row = g.text(&line, 12.0, 400.0, MUTED);
        // SAFETY: `original` initialized `out` as the version container `Div`, and `g.child` moves it back.
        let container = unsafe { out.read_unaligned() };
        let container = g.style(g.flex_col(container), |style| {
            style.px::<2>(style.layout.gap, 2.0);
        });
        // SAFETY: `out` is the caller's writable sret slot for the returned `Div`.
        unsafe { out.write_unaligned(g.child(container, row)) };
    }));
    out
}

pub(super) fn install(image: &Image) {
    #[cfg(target_arch = "x86_64")]
    let entry = footer_child_detour as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    let entry = footer_child_entry as *const () as usize;
    let found = locate(image).map(|(site, callee)| (site, callee, entry)).or_else(|err| {
        let native = better_activities::native().ok_or(err)?;
        locate_row(image, native.push_element)
            .map(|(site, callee)| (site, callee, footer_row_detour as *const () as usize))
    });
    match found.and_then(|(site, callee, entry)| {
        replace_direct_call(image, site, callee, entry, || {
            FOOTER_CHILD.store(callee, Ordering::Release);
            Ok(())
        })
        .map(|()| site)
    }) {
        Ok(site) => crate::log(&format!(
            "settings: sidebar footer version hooked at {:#x}",
            site - image.base
        )),
        Err(err) => crate::log(&format!("settings: sidebar footer version unavailable: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn formats_the_footer_version_line_from_hash_and_build_kind() {
        assert_eq!(
            format_version_line(Some("3da8577e4abcdef0123456"), false),
            "Deadbolt 3da8577e4 (Standalone)"
        );
        assert_eq!(
            format_version_line(Some("3da8577e4abcdef0123456"), true),
            "Deadbolt 3da8577e4 (Dev Build)"
        );
        assert_eq!(format_version_line(Some(""), false), "Deadbolt unknown (Standalone)");
        assert_eq!(format_version_line(None, true), "Deadbolt unknown (Dev Build)");
    }

    #[test]
    fn locates_the_settings_sidebar_footer_version_append() {
        for fixture in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(fixture) else {
                continue;
            };
            let (site, callee) = locate(&image)
                .or_else(|_| locate_row(&image, better_activities::locate(&image)?[0].push_element))
                .unwrap_or_else(|error| panic!("{fixture}: {error}"));
            let mut pins = Pins::open(&image, "settings_footer");
            pins.pin("version_append_call", Address(site - image.base));
            pins.address("version_append", callee);
        }
    }
}
