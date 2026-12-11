use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{functions_referencing, x86_entry};
use crate::api::settings_model;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static PIN_A_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static PIN_B_TRAMP: AtomicUsize = AtomicUsize::new(0);

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_bypass_pin_prompt(image: &Image) -> Result<(usize, usize), String> {
    let closure_fns: Vec<usize> = functions_referencing(
        image,
        b"discord_desktop_chat::chat::dialogs::pin_message_shared::toggle::{{closure}}",
    )
    .into_iter()
    .collect();
    let [hop0] = closure_fns[..] else {
        return Err(format!("pin closure not unique ({})", closure_fns.len()));
    };
    let mut hop1s: Vec<usize> = image
        .call_refs(hop0)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    hop1s.sort_unstable();
    hop1s.dedup();
    let [hop1] = hop1s[..] else {
        return Err(format!("pin hop1 not unique ({})", hop1s.len()));
    };
    let mut toggles: Vec<usize> = image
        .call_refs(hop1)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    toggles.sort_unstable();
    toggles.dedup();
    let [toggle] = toggles[..] else {
        return Err(format!("pin toggle fn not unique ({})", toggles.len()));
    };
    let mut dispatchers: Vec<usize> = image
        .call_refs(toggle)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    dispatchers.sort_unstable();
    dispatchers.dedup();
    match dispatchers[..] {
        [a, b] => Ok((a, b)),
        _ => Err(format!("pin dispatchers expected 2, found {}", dispatchers.len())),
    }
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub fn locate_bypass_pin_prompt_x86(image: &Image) -> Result<usize, String> {
    let toggles = image.functions_at_column(b"dialogs/pin_message_shared.rs", 10);
    let [(toggle, _)] = toggles[..] else {
        return Err(format!(
            "pin_message_shared::toggle not unique ({} matches)",
            toggles.len()
        ));
    };
    x86_entry(image, toggle, 5)
}

extern "C-unwind" fn pin_a_detour(a0: usize, a1: usize, skip_confirm: usize, a3: usize, a4: usize) -> usize {
    let skip = if settings_model::get_or("plugins.BypassPinPrompt.enabled", false) {
        1
    } else {
        skip_confirm
    };
    let orig = PIN_A_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(orig) };
    f(a0, a1, skip, a3, a4)
}

#[cfg(target_arch = "aarch64")]
extern "C" fn pin_b_detour(a0: usize, a1: usize, skip_confirm: usize, a3: usize, a4: usize) -> usize {
    let skip = if settings_model::get_or("plugins.BypassPinPrompt.enabled", false) {
        1
    } else {
        skip_confirm
    };
    let orig = PIN_B_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(orig) };
    f(a0, a1, skip, a3, a4)
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_bypass_pin_prompt(image) {
        Ok((a, b)) => {
            let ha = unsafe { Hook::install(a, pin_a_detour as *const () as usize, &PIN_A_TRAMP) };
            let hb = unsafe { Hook::install(b, pin_b_detour as *const () as usize, &PIN_B_TRAMP) };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    format!(
                        "BypassPinPrompt: hooked dispatchers at {:#x} and {:#x}",
                        a - image.base,
                        b - image.base
                    )
                }
                (ra, rb) => format!("BypassPinPrompt: hook failed (a={:?}, b={:?})", ra.err(), rb.err()),
            }
        }
        Err(e) => format!("BypassPinPrompt: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    match locate_bypass_pin_prompt_x86(image) {
        // SAFETY: `target` starts pin_message_shared::toggle and the detour forwards all 5 arguments.
        Ok(target) => match unsafe { Hook::install(target, pin_a_detour as *const () as usize, &PIN_A_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                format!("BypassPinPrompt: hooked toggle at {:#x}", target - image.base)
            }
            Err(e) => format!("BypassPinPrompt: hook failed: {e}"),
        },
        Err(e) => format!("BypassPinPrompt: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_sites() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "bypass_pin_prompt");
            if image.arm64 {
                let pin = locate_bypass_pin_prompt(&image).ok();
                pins.pin("dispatcher_a", pin.map(|(a, _)| at(a)));
                pins.pin("dispatcher_b", pin.map(|(_, b)| at(b)));
                continue;
            }
            pins.pin("toggle", locate_bypass_pin_prompt_x86(&image).ok().map(at));
        }
    }
}
