// Appends Equicord's version line to Phoenix's settings sidebar footer right below
// Phoenix's own version row and above the legal links row.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::components::gpui::{self, Div, Gpui};
use crate::utils::arguments;
use crate::utils::flow;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Image, Slots, Survivors, choose};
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
    format!("Equicord {hash} ({kind})")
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
    match locate(image).and_then(|(site, callee)| {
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
            "Equicord 3da8577e4 (Standalone)"
        );
        assert_eq!(
            format_version_line(Some("3da8577e4abcdef0123456"), true),
            "Equicord 3da8577e4 (Dev Build)"
        );
        assert_eq!(format_version_line(Some(""), false), "Equicord unknown (Standalone)");
        assert_eq!(format_version_line(None, true), "Equicord unknown (Dev Build)");
    }

    #[test]
    fn locates_the_settings_sidebar_footer_version_append() {
        for fixture in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(fixture) else {
                continue;
            };
            let (site, callee) = locate(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
            let mut pins = Pins::open(&image, "settings_footer");
            pins.pin("version_append_call", Address(site - image.base));
            pins.address("version_append", callee);
        }
    }
}
