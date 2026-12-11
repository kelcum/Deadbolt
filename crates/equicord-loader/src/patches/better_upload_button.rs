use std::collections::{HashSet, VecDeque};
#[cfg(target_arch = "aarch64")]
use std::ffi::c_void;
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{adrp_add_targets, follow_tail_branches, read_u32, read_vtable_fn};
#[cfg(target_arch = "aarch64")]
use crate::api::settings_model;
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static UPLOAD_BTN_TRAMP: AtomicUsize = AtomicUsize::new(0);

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_better_upload_button(image: &Image) -> Result<usize, String> {
    let sites: Vec<usize> = image
        .find(b"CHAT_ATTACH_PLUS_BUTTON_A11Y_LABEL")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    if sites.is_empty() {
        return Err("CHAT_ATTACH_PLUS_BUTTON_A11Y_LABEL not found".to_owned());
    }

    // `cmp x22, #2` = `subs xzr, x22, #2` = `0xf100_0adf`.
    const CMP_X22_2: u32 = 0xf100_0adf;

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for site in sites {
        if let Some((_, fe)) = image.function_bounds(site) {
            let end = (site + 0x2a0).min(fe);
            for (_, callee) in image.calls_in(site, end) {
                queue.push_back((follow_tail_branches(image, callee), 0usize));
            }
        }
    }

    let mut matches = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 5 || visited.len() > 2500 || !visited.insert(func) {
            continue;
        }
        let Some((fs, fe)) = image.function_bounds(func) else {
            continue;
        };
        let fsize = fe - fs;
        if fsize <= 0x100 {
            let cmp_count = (fs..fe)
                .step_by(4)
                .filter(|&pc| read_u32(image, pc) == Some(CMP_X22_2))
                .count();
            if cmp_count >= 2 {
                matches.push(func);
                continue;
            }
        }
        if depth < 5 && fsize <= 0x2000 {
            for (_, raw_callee) in image.calls_in(fs, fe) {
                let next = follow_tail_branches(image, raw_callee);
                if !visited.contains(&next) && image.function_bounds(next).is_some_and(|(s, e)| e - s <= 0x2000) {
                    queue.push_back((next, depth + 1));
                }
            }
            for (_, vt) in adrp_add_targets(image, fs, fe) {
                if let Some(vf) = read_vtable_fn(image, vt + 0x20) {
                    let next = follow_tail_branches(image, vf);
                    if !visited.contains(&next) && image.function_bounds(next).is_some_and(|(s, e)| e - s <= 0x2000) {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
        }
    }
    matches.sort_unstable();
    matches.dedup();
    match matches[..] {
        [target] => Ok(target),
        _ => Err(format!("ChatPane::on_attach_click not unique ({} matches)", matches.len())),
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn upload_button_detour(pane: *mut c_void, click_count: usize, window: *mut c_void, cx: *mut c_void) {
    let effective = if settings_model::get_or("plugins.BetterUploadButton.enabled", false) {
        match click_count {
            1 => 2,
            2 => 1,
            other => other,
        }
    } else {
        click_count
    };
    let orig = UPLOAD_BTN_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut c_void, usize, *mut c_void, *mut c_void) = unsafe { std::mem::transmute(orig) };
    f(pane, effective, window, cx);
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_better_upload_button(image) {
        Ok(target) => match unsafe {
            Hook::install(target, upload_button_detour as *const () as usize, &UPLOAD_BTN_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                format!(
                    "BetterUploadButton: hooked on_attach_click at {:#x}",
                    target - image.base
                )
            }
            Err(e) => format!("BetterUploadButton: hook failed: {e}"),
        },
        Err(e) => format!("BetterUploadButton: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(_image: &Image) -> String {
    "BetterUploadButton: arm64 only, on_attach_click is not found on x86".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_arm64_sites() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if !image.arm64 {
                continue;
            }
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "better_upload_button");
            pins.pin("on_attach_click", locate_better_upload_button(&image).ok().map(at));
        }
    }
}
