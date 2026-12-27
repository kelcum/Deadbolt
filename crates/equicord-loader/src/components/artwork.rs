use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::borrow::Cow;
use std::sync::{Arc, LazyLock, RwLock};

use crate::api::settings_model;
use crate::components::gpui;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

pub const DONATIONS: &str = "equicord/settings/donations.svg";
pub const CONTRIBUTIONS: &str = "equicord/settings/contributions.svg";
pub const BADGE_PATTERN: &str = "equicord/settings/badge-pattern.svg";
pub const BADGE_CREST: &str = "equicord/settings/badge-crest.png";
pub const DONOR_EMOJI: &str = "equicord/settings/donor.png";
pub const VENCORD_EMOJI: &str = "equicord/settings/vencord-donor.png";
pub const CONTRIBUTOR_EMOJI: &str = "equicord/settings/contributor.png";
pub const RESTART: &str = "equicord/settings/restart.svg";
pub const FOLDER: &str = "equicord/settings/folder.svg";
pub const GITHUB: &str = "equicord/settings/github.svg";
pub const VENCORD_BADGE: &str = "equicord/settings/vencord-badge.png";
pub const EQUICORD_BADGE: &str = "equicord/settings/equicord-badge.png";
pub const DEADBOLT_BADGE: &str = "equicord/settings/deadbolt-badge.png";
pub const MODIFIED_BADGE: &str = "equicord/settings/modified-badge.png";
pub const USERPLUGIN_BADGE: &str = "equicord/settings/userplugin-badge.png";
pub const CHEVRON_RIGHT: &str = "equicord/settings/chevron-right.svg";
pub const PAINTBRUSH: &str = "equicord/settings/paintbrush.svg";
pub const GAME_CONTROLLER: &str = "equicord/user-area/game-controller.svg";
pub const GAME_CONTROLLER_SLASH: &str = "equicord/user-area/game-controller-slash.svg";
macro_rules! platform_icon {
    ($name:literal) => {
        (
            concat!("equicord/platform/", $name, ".svg"),
            include_bytes!(concat!("../assets/platform/", $name, ".svg")),
        )
    };
}
macro_rules! song_logo {
    ($name:literal) => {
        (
            concat!("equicord/songlink/", $name, ".png"),
            include_bytes!(concat!("../assets/songlink/", $name, ".png")),
        )
    };
}

// Equicord SpecialCard artwork from sticker 1311070116305436712, wrapped for GPUI.
static ASSETS: &[(&str, &[u8])] = &[
    ("equicord/ghost.svg", include_bytes!("../assets/ghost.svg")),
    ("equicord/permissions.svg", include_bytes!("../assets/permissions.svg")),
    (DONATIONS, include_bytes!("../assets/donation-pattern.svg")),
    (CONTRIBUTIONS, include_bytes!("../assets/contribution-pattern.svg")),
    (BADGE_PATTERN, include_bytes!("../assets/badge-pattern.svg")),
    (BADGE_CREST, include_bytes!("../assets/badge-crest.png")),
    (DONOR_EMOJI, include_bytes!("../assets/donor-emoji.png")),
    (VENCORD_EMOJI, include_bytes!("../assets/vencord-donor-emoji.png")),
    (CONTRIBUTOR_EMOJI, include_bytes!("../assets/contributor-emoji.png")),
    (RESTART, include_bytes!("../assets/restart-icon.svg")),
    (FOLDER, include_bytes!("../assets/folder-icon.svg")),
    (GITHUB, include_bytes!("../assets/github-icon.svg")),
    (VENCORD_BADGE, include_bytes!("../assets/vencord-badge.png")),
    (DEADBOLT_BADGE, include_bytes!("../assets/deadbolt-badge.png")),
    (EQUICORD_BADGE, include_bytes!("../assets/equicord-badge.png")),
    (MODIFIED_BADGE, include_bytes!("../assets/modified-badge.png")),
    (USERPLUGIN_BADGE, include_bytes!("../assets/userplugin-badge.png")),
    (CHEVRON_RIGHT, include_bytes!("../assets/chevron-right.svg")),
    (PAINTBRUSH, include_bytes!("../assets/paintbrush-icon.svg")),
    (GAME_CONTROLLER, include_bytes!("../assets/game-controller.svg")),
    (
        GAME_CONTROLLER_SLASH,
        include_bytes!("../assets/game-controller-slash.svg"),
    ),
    (
        crate::plugin_api::deadbolt_splash::CREST,
        include_bytes!("../assets/deadbolt-splash-crest.gif"),
    ),
    (
        crate::plugin_api::deadbolt_splash::BACKGROUND,
        include_bytes!("../assets/deadbolt-splash-background.png"),
    ),
    platform_icon!("desktop"),
    platform_icon!("web"),
    platform_icon!("mobile"),
    platform_icon!("vr"),
    platform_icon!("suncord"),
    platform_icon!("vencord"),
    song_logo!("amazonMusic"),
    song_logo!("spotify"),
    song_logo!("itunes"),
    song_logo!("appleMusic"),
    song_logo!("youtube"),
    song_logo!("youtubeMusic"),
    song_logo!("google"),
    song_logo!("googleMusic"),
    song_logo!("pandora"),
    song_logo!("deezer"),
    song_logo!("tidal"),
    song_logo!("amazonStore"),
    song_logo!("soundcloud"),
    song_logo!("napster"),
    song_logo!("yandex"),
    song_logo!("spinrilla"),
    song_logo!("audius"),
    song_logo!("audiomack"),
    song_logo!("anghami"),
    song_logo!("boomplay"),
    song_logo!("bandcamp"),
];
// Images fetched at run time, such as plugin author avatars.
type RuntimeAsset = (Cow<'static, str>, Arc<[u8]>);
static RUNTIME: RwLock<Vec<RuntimeAsset>> = RwLock::new(Vec::new());
static LOAD: AtomicUsize = AtomicUsize::new(0);
static MANA_LOAD: AtomicUsize = AtomicUsize::new(0);
static ALLOCATE: AtomicUsize = AtomicUsize::new(0);
static LOADED: AtomicBool = AtomicBool::new(false);

fn snowflake(path: &str) -> Option<&'static [u8]> {
    let name = path.strip_prefix("equicord/snowfall/")?;
    static FRAMES: LazyLock<std::collections::HashMap<String, Vec<u8>>> = LazyLock::new(|| {
        let mut frames = std::collections::HashMap::new();
        for (shape, arms, branch) in [
            (0, 6, "M12 12V1M8.5 4L12 7.5 15.5 4"),
            (1, 8, "M12 12V1M10.5 4L12 5.5 13.5 4"),
            (2, 6, "M12 12L10 6 12 1 14 6Z"),
        ] {
            let step = 360.0 / f64::from(arms);
            let branches = (0..arms)
                .map(|arm| {
                    let angle = f64::from(arm) * step;
                    format!(r#"<path transform="rotate({angle} 12 12)" d="{branch}"/>"#)
                })
                .collect::<String>();
            for frame in 0..12 {
                let angle = f64::from(frame) * step / 12.0;
                let svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g transform="rotate({angle} 12 12)" fill="none" stroke="white" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{branches}</g></svg>"#
                );
                frames.insert(format!("{shape}-{frame}.svg"), svg.into_bytes());
            }
        }
        frames
    });
    FRAMES.get(name).map(Vec::as_slice)
}

#[repr(C)]
struct Loaded {
    capacity: usize,
    bytes: *mut u8,
    len: usize,
}

const STATUS_ONLINE_SVG: &[u8] = b"mana/status-online.svg";

#[inline]
fn remap_color_sighted_asset(req: &[u8]) -> Option<&'static [u8]> {
    if matches!(
        req,
        b"mana/status-idle.svg"
            | b"mana/status-dnd.svg"
            | b"mana/status-offline.svg"
            | b"mana/status-streaming.svg"
            | b"mana/status-invisible.svg"
            | b"mana/status-online-mobile.svg"
    ) && settings_model::get_or("plugins.ColorSighted.enabled", false)
    {
        Some(STATUS_ONLINE_SVG)
    } else {
        None
    }
}

/// Writes our copy of the asset at `req` into `sret`, or returns false when it is not ours.
///
/// # Safety
/// `sret` is writable for one `Loaded` and `allocate` is the host allocator the host frees it with.
unsafe fn serve(req: &[u8], allocate: usize, sret: *mut Loaded) -> bool {
    let replacement = crate::api::styles::options::icon(req);
    let emoji = super::emoji_images::replacement(req);
    let fetched;
    let asset: &[u8] = if let Some(bytes) = replacement.as_deref().or(emoji.as_deref()) {
        bytes
    } else if !req.starts_with(b"equicord/") {
        return false;
    } else if let Some(svg) = std::str::from_utf8(req).ok().and_then(snowflake) {
        svg
    } else {
        match ASSETS.iter().find(|&&(name, _)| name.as_bytes() == req) {
            Some(&(_, asset)) => asset,
            None => {
                let runtime = RUNTIME.read().unwrap_or_else(|err| err.into_inner());
                let Some((_, bytes)) = runtime.iter().find(|(name, _)| name.as_bytes() == req) else {
                    return false;
                };
                fetched = bytes.clone();
                &fetched
            }
        }
    };
    if req == DONATIONS.as_bytes() && !LOADED.swap(true, Ordering::Relaxed) {
        crate::log("settings: donation artwork loaded");
    }
    // SAFETY: the caller hands the host allocator, and the host owns and frees the returned Vec with it.
    unsafe {
        let allocate: extern "C" fn(usize, usize) -> *mut u8 = core::mem::transmute(allocate);
        let bytes = allocate(asset.len(), 1);
        if bytes.is_null() {
            return false;
        }
        core::ptr::copy_nonoverlapping(asset.as_ptr(), bytes, asset.len());
        sret.write(Loaded {
            capacity: asset.len(),
            bytes,
            len: asset.len(),
        });
    }
    true
}

#[cfg(not(target_arch = "aarch64"))]
unsafe extern "C-unwind" fn load(sret: *mut Loaded, path: *const u8, len: usize) -> *mut Loaded {
    let allocate = ALLOCATE.load(Ordering::Acquire);
    // SAFETY: host passes a valid UTF-8 asset path slice.
    let req = unsafe { std::slice::from_raw_parts(path, len) };
    if let Some(remapped) = remap_color_sighted_asset(req) {
        let original: unsafe extern "C-unwind" fn(*mut Loaded, *const u8, usize) -> *mut Loaded =
            unsafe { core::mem::transmute(LOAD.load(Ordering::Acquire)) };
        return unsafe { original(sret, remapped.as_ptr(), remapped.len()) };
    }
    // SAFETY: sret is the host's return slot and allocate its allocator.
    if allocate != 0 && unsafe { serve(req, allocate, sret) } {
        return sret;
    }
    // SAFETY: the hook trampoline shares the asset loader's ABI.
    let original: unsafe extern "C-unwind" fn(*mut Loaded, *const u8, usize) -> *mut Loaded =
        unsafe { core::mem::transmute(LOAD.load(Ordering::Acquire)) };
    unsafe { original(sret, path, len) }
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {eq_artwork_entry}",
    "{eq_artwork_entry}:",
    "mov x2, x8",
    "b {eq_artwork_load}",
    eq_artwork_entry = sym eq_artwork_entry,
    eq_artwork_load = sym eq_artwork_load,
);

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_artwork_entry();
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
unsafe extern "C-unwind" fn eq_artwork_load(
    path: *const u8,
    len: usize,
    sret: *mut Loaded,
) -> crate::utils::arm64::Pair {
    let allocate = ALLOCATE.load(Ordering::Acquire);
    // SAFETY: host passes a valid UTF-8 asset path slice.
    let req = unsafe { std::slice::from_raw_parts(path, len) };
    if let Some(remapped) = remap_color_sighted_asset(req) {
        let tramp = LOAD.load(Ordering::Acquire);
        return unsafe {
            crate::utils::arm64::call_sret(
                tramp,
                sret.cast(),
                [remapped.as_ptr() as usize, remapped.len(), 0, 0, 0, 0, 0, 0],
            )
        };
    }
    // SAFETY: sret is the host's return slot and allocate its allocator.
    if allocate != 0 && unsafe { serve(req, allocate, sret) } {
        return crate::utils::arm64::Pair(0, 0);
    }
    let tramp = LOAD.load(Ordering::Acquire);
    // SAFETY: the hook trampoline shares the asset loader's ABI (sret in x8, path/len in x0/x1).
    unsafe { crate::utils::arm64::call_sret(tramp, sret.cast(), [path as usize, len, 0, 0, 0, 0, 0, 0]) }
}

#[cfg(not(target_arch = "aarch64"))]
unsafe extern "C-unwind" fn mana_load(sret: *mut Loaded, path: *const u8, len: usize) -> *mut Loaded {
    // SAFETY: host passes a valid UTF-8 asset path slice.
    let req = unsafe { std::slice::from_raw_parts(path, len) };
    let original: unsafe extern "C-unwind" fn(*mut Loaded, *const u8, usize) -> *mut Loaded =
        unsafe { core::mem::transmute(MANA_LOAD.load(Ordering::Acquire)) };
    if let Some(remapped) = remap_color_sighted_asset(req) {
        return unsafe { original(sret, remapped.as_ptr(), remapped.len()) };
    }
    let allocate = ALLOCATE.load(Ordering::Acquire);
    if allocate != 0 && req.starts_with(b"mana/") && unsafe { serve(req, allocate, sret) } {
        return sret;
    }
    unsafe { original(sret, path, len) }
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {eq_mana_artwork_entry}",
    "{eq_mana_artwork_entry}:",
    "mov x2, x8",
    "b {eq_mana_artwork_load}",
    eq_mana_artwork_entry = sym eq_mana_artwork_entry,
    eq_mana_artwork_load = sym eq_mana_artwork_load,
);

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_mana_artwork_entry();
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
unsafe extern "C-unwind" fn eq_mana_artwork_load(
    path: *const u8,
    len: usize,
    sret: *mut Loaded,
) -> crate::utils::arm64::Pair {
    // SAFETY: host passes a valid UTF-8 asset path slice.
    let req = unsafe { std::slice::from_raw_parts(path, len) };
    let tramp = MANA_LOAD.load(Ordering::Acquire);
    if let Some(remapped) = remap_color_sighted_asset(req) {
        return unsafe {
            crate::utils::arm64::call_sret(
                tramp,
                sret.cast(),
                [remapped.as_ptr() as usize, remapped.len(), 0, 0, 0, 0, 0, 0],
            )
        };
    }
    let allocate = ALLOCATE.load(Ordering::Acquire);
    if allocate != 0 && req.starts_with(b"mana/") && unsafe { serve(req, allocate, sret) } {
        return crate::utils::arm64::Pair(0, 0);
    }
    // SAFETY: the hook trampoline shares the asset loader's ABI (sret in x8, path/len in x0/x1).
    unsafe { crate::utils::arm64::call_sret(tramp, sret.cast(), [path as usize, len, 0, 0, 0, 0, 0, 0]) }
}

#[cfg(test)]
pub(super) fn has_runtime(path: &str) -> bool {
    RUNTIME.read().unwrap().iter().any(|(name, _)| name == path)
}

pub fn has(path: &str) -> bool {
    snowflake(path).is_some() || ASSETS.iter().any(|&(asset, _)| asset == path)
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
/// Serves `bytes` at `path`, in place of what was there before.
pub fn add(path: impl Into<Cow<'static, str>>, bytes: impl Into<Arc<[u8]>>) {
    let (path, bytes) = (path.into(), bytes.into());
    let mut runtime = RUNTIME.write().unwrap_or_else(|err| err.into_inner());
    match runtime.iter_mut().find(|(name, _)| *name == path) {
        Some(entry) => entry.1 = bytes,
        None => runtime.push((path, bytes)),
    }
}

/// Stops serving `path` and frees its bytes.
pub fn remove(path: &str) {
    RUNTIME
        .write()
        .unwrap_or_else(|err| err.into_inner())
        .retain(|(name, _)| name != path);
}

pub fn install(image: &Image) -> String {
    crate::api::styles::options::reload_icons();
    super::emoji_images::restore();
    let loader = match gpui::asset_loader(image) {
        Ok(loader) => loader,
        Err(err) => return format!("artwork: asset loader not hooked: {err}"),
    };
    #[cfg(not(target_arch = "aarch64"))]
    let entry = load as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    let entry = eq_artwork_entry as *const () as usize;
    // SAFETY: this is the native asset loader, matched by bundle identity and call shape, and the host has no
    // thread running it yet.
    let status = match unsafe { Hook::install(loader, entry, &LOAD) } {
        Ok(_) => format!("artwork: asset loader hooked at {loader:#x}"),
        Err(err) => return format!("artwork: asset loader not hooked: {err}"),
    };
    // Also hook the separate `mana` asset bundle (`mana/status-*.svg`) for ColorSighted.
    if let Ok(mana_loader) = gpui::mana_asset_loader(image)
        && mana_loader != loader
    {
        #[cfg(not(target_arch = "aarch64"))]
        let mana_entry = mana_load as *const () as usize;
        #[cfg(target_arch = "aarch64")]
        let mana_entry = eq_mana_artwork_entry as *const () as usize;
        // SAFETY: same GPUI `AssetSource::load` ABI on the `mana` bundle.
        if let Ok(hook) = unsafe { Hook::install(mana_loader, mana_entry, &MANA_LOAD) } {
            std::mem::forget(hook);
            crate::log(&format!(
                "artwork: hooked mana asset loader at {:#x} for ColorSighted",
                mana_loader - image.base
            ));
        }
    }
    status
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub fn allocator() -> usize {
    ALLOCATE.load(Ordering::Acquire)
}

pub fn ready(allocator: usize) {
    ALLOCATE.store(allocator, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn served(path: &str) -> Vec<Vec<u8>> {
        let runtime = RUNTIME.read().unwrap_or_else(|err| err.into_inner());
        runtime
            .iter()
            .filter(|(name, _)| name == path)
            .map(|(_, bytes)| bytes.to_vec())
            .collect()
    }

    #[test]
    fn adding_a_path_again_replaces_its_bytes_and_removing_frees_them() {
        let path = "equicord/nobody/art.png";
        add(path, vec![1u8, 2]);
        add(path, vec![3u8]);
        assert_eq!(served(path), [vec![3u8]]);
        remove(path);
        assert!(served(path).is_empty());
    }
}
