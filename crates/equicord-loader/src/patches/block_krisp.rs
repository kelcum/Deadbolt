use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{functions_referencing, x86_entry};
use crate::api::settings_model;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static KRISP_INIT_TRAMP: AtomicUsize = AtomicUsize::new(0);

pub fn locate_block_krisp(image: &Image) -> Result<usize, String> {
    let fns: Vec<usize> = functions_referencing(image, b"krispGlobalInit: Null input argument")
        .into_iter()
        .collect();
    match fns[..] {
        [target] => x86_entry(image, target, 3),
        _ => Err(format!("krispGlobalInit not unique ({} matches)", fns.len())),
    }
}

extern "C-unwind" fn krisp_init_detour(working_dir: *const c_void, log_cb: *const c_void, log_level: i32) -> i32 {
    if settings_model::get_or("plugins.BlockKrisp.enabled", false) {
        return 1;
    }
    let orig = KRISP_INIT_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*const c_void, *const c_void, i32) -> i32 = unsafe { std::mem::transmute(orig) };
    f(working_dir, log_cb, log_level)
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_block_krisp(image) {
        Ok(target) => {
            match unsafe { Hook::install(target, krisp_init_detour as *const () as usize, &KRISP_INIT_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    format!("BlockKrisp: hooked krispGlobalInit at {:#x}", target - image.base)
                }
                Err(e) => format!("BlockKrisp: hook failed: {e}"),
            }
        }
        Err(e) => format!("BlockKrisp: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    match locate_block_krisp(image) {
        Ok(target) => {
            match unsafe { Hook::install(target, krisp_init_detour as *const () as usize, &KRISP_INIT_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    format!("BlockKrisp: hooked krispGlobalInit at {:#x}", target - image.base)
                }
                Err(e) => format!("BlockKrisp: hook failed: {e}"),
            }
        }
        #[cfg(windows)]
        Err(_) => format!(
            "BlockKrisp: {}",
            crate::patches::krisp::watch_media_library(|base, size| {
                match locate_block_krisp(&Image::loaded(base, size)) {
                    // SAFETY: `target` starts krispGlobalInit, the detour forwards all three arguments.
                    Ok(target) => match unsafe {
                        Hook::install(target, krisp_init_detour as *const () as usize, &KRISP_INIT_TRAMP)
                    } {
                        Ok(h) => {
                            std::mem::forget(h);
                            format!("hooked krispGlobalInit at {:#x} in the media library", target - base)
                        }
                        Err(e) => format!("hook failed: {e}"),
                    },
                    Err(e) => format!("media library: {e}"),
                }
            })
        ),
        #[cfg(not(windows))]
        Err(e) => format!("BlockKrisp: {e}"),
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
            let mut pins = Pins::open(&image, "block_krisp");
            pins.pin("krisp_global_init", locate_block_krisp(&image).ok().map(at));
        }
    }
}
