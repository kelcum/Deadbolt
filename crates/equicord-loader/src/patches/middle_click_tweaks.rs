#[cfg(target_arch = "aarch64")]
use std::ffi::c_void;
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::functions_referencing;
#[cfg(target_arch = "aarch64")]
use crate::api::settings_model;
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static MAC_OPEN_URL_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static PLATFORM_OPEN_URL_TRAMP: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub struct MiddleClickTweaksTargets {
    pub mac_open_url: usize,
    pub platform_open_url: usize,
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_middle_click_tweaks(image: &Image) -> Result<MiddleClickTweaksTargets, String> {
    let shims = functions_referencing(image, b"openURL:\0");
    if shims.len() != 1 {
        return Err(format!("NSWorkspace::openURL: shim not unique ({} matches)", shims.len()));
    }
    let shim = *shims.iter().next().unwrap();
    let mut callers: Vec<usize> = image
        .call_refs(shim)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    let gpui_refs = functions_referencing(image, b"gpui_macos::platform");
    let plat_refs = functions_referencing(image, b"NSWorkspace found no application to open it");
    let mac_hits: Vec<usize> = callers.iter().copied().filter(|f| gpui_refs.contains(f)).collect();
    let plat_hits: Vec<usize> = callers.iter().copied().filter(|f| plat_refs.contains(f)).collect();
    let [mac_open_url] = mac_hits[..] else {
        return Err(format!("MacPlatform::open_url not unique ({} matches)", mac_hits.len()));
    };
    let [platform_open_url] = plat_hits[..] else {
        return Err(format!(
            "discord_desktop_platform::open_url not unique ({} matches)",
            plat_hits.len()
        ));
    };
    Ok(MiddleClickTweaksTargets {
        mac_open_url,
        platform_open_url,
    })
}

#[cfg(target_arch = "aarch64")]
fn is_media_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.contains("cdn.discordapp.com/")
        || lower.contains("media.discordapp.net/")
        || lower.contains("images-ext-")
        || lower.contains("tenor.com/")
        || lower.contains("giphy.com/")
    {
        return true;
    }
    let path = lower.split(['?', '#']).next().unwrap_or("");
    [
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp", ".svg", ".mp4", ".webm", ".mov", ".m4v", ".mp3",
        ".ogg", ".wav", ".flac",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

#[cfg(target_arch = "aarch64")]
fn should_block_middle_click_url(url_ptr: *const u8, url_len: usize) -> bool {
    if !settings_model::get_or("plugins.MiddleClickTweaks.enabled", false) {
        return false;
    }
    let scope = settings_model::value("plugins.MiddleClickTweaks.openScope")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "none".to_owned());
    if scope == "none" {
        return false;
    }
    let threshold = settings_model::value("plugins.MiddleClickTweaks.pasteThreshold")
        .and_then(|v| v.as_f64())
        .map(|n| n.round().max(1.0) as u64)
        .unwrap_or(100);
    #[cfg(target_os = "macos")]
    if crate::patches::macos_appkit::ms_since_middle_click() > threshold {
        return false;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = threshold;
        return false;
    }
    let url = if !url_ptr.is_null() && url_len > 0 && url_len <= 16_384 {
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(url_ptr, url_len) }).unwrap_or("")
    } else {
        ""
    };
    match scope.as_str() {
        "both" => true,
        "media" => is_media_url(url),
        "links" => !is_media_url(url),
        _ => false,
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn mac_open_url_detour(platform: *const c_void, url_ptr: *const u8, url_len: usize) {
    if should_block_middle_click_url(url_ptr, url_len) {
        return;
    }
    let orig = MAC_OPEN_URL_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, *const u8, usize) = unsafe { std::mem::transmute(orig) };
    f(platform, url_ptr, url_len);
}

#[cfg(target_arch = "aarch64")]
extern "C" fn platform_open_url_detour(
    this: *const c_void,
    url_ptr: *const u8,
    url_len: usize,
) -> *mut c_void {
    if should_block_middle_click_url(url_ptr, url_len) {
        return std::ptr::null_mut();
    }
    let orig = PLATFORM_OPEN_URL_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, *const u8, usize) -> *mut c_void =
        unsafe { std::mem::transmute(orig) };
    f(this, url_ptr, url_len)
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_middle_click_tweaks(image) {
        Ok(targets) => {
            let ha = unsafe {
                Hook::install(
                    targets.mac_open_url,
                    mac_open_url_detour as *const () as usize,
                    &MAC_OPEN_URL_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.platform_open_url,
                    platform_open_url_detour as *const () as usize,
                    &PLATFORM_OPEN_URL_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    format!(
                        "MiddleClickTweaks: hooked open_url at {:#x} and {:#x}",
                        targets.mac_open_url - image.base,
                        targets.platform_open_url - image.base,
                    )
                }
                (ra, rb) => format!(
                    "MiddleClickTweaks: hook failed (mac={:?}, plat={:?})",
                    ra.err(),
                    rb.err()
                ),
            }
        }
        Err(e) => format!("MiddleClickTweaks: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(_image: &Image) -> String {
    "MiddleClickTweaks: macOS only, it needs the AppKit middle-click time".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_arm64_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let mid_click = locate_middle_click_tweaks(&image).expect("MiddleClickTweaks");
        assert!(mid_click.mac_open_url > image.base && mid_click.platform_open_url > image.base);
        assert_ne!(mid_click.mac_open_url, mid_click.platform_open_url);
    }
}
