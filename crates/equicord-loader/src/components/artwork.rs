use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::RwLock;

use crate::components::gpui;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

pub const DONATIONS: &str = "equicord/settings/donations.svg";
pub const CONTRIBUTIONS: &str = "equicord/settings/contributions.svg";
pub const DONOR_EMOJI: &str = "equicord/settings/donor.png";
pub const VENCORD_EMOJI: &str = "equicord/settings/vencord-donor.png";
pub const CONTRIBUTOR_EMOJI: &str = "equicord/settings/contributor.png";
pub const RESTART: &str = "equicord/settings/restart.svg";
pub const FOLDER: &str = "equicord/settings/folder.svg";
pub const GITHUB: &str = "equicord/settings/github.svg";
// The sidebar only takes Phoenix's own icons, so an unused one carries Equicord's plugins icon.
pub const PLUGINS: &str = "icons/ExperimentalPineappleHouse.svg";
// Equicord SpecialCard artwork from sticker 1311070116305436712, wrapped for GPUI.
static ASSETS: [(&str, &[u8]); 9] = [
    (DONATIONS, include_bytes!("../assets/donation-pattern.svg")),
    (CONTRIBUTIONS, include_bytes!("../assets/contribution-pattern.svg")),
    (DONOR_EMOJI, include_bytes!("../assets/donor-emoji.png")),
    (VENCORD_EMOJI, include_bytes!("../assets/vencord-donor-emoji.png")),
    (CONTRIBUTOR_EMOJI, include_bytes!("../assets/contributor-emoji.png")),
    (RESTART, include_bytes!("../assets/restart-icon.svg")),
    (FOLDER, include_bytes!("../assets/folder-icon.svg")),
    (GITHUB, include_bytes!("../assets/github-icon.svg")),
    (PLUGINS, include_bytes!("../assets/plugins-icon.svg")),
];
// Images fetched at run time, such as plugin author avatars.
static RUNTIME: RwLock<Vec<(&str, &[u8])>> = RwLock::new(Vec::new());
static LOAD: AtomicUsize = AtomicUsize::new(0);
static ALLOCATE: AtomicUsize = AtomicUsize::new(0);
static LOADED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct Loaded {
    capacity: usize,
    bytes: *mut u8,
    len: usize,
}

unsafe extern "C" fn load(sret: *mut Loaded, path: *const u8, len: usize) -> *mut Loaded {
    let runtime = RUNTIME.read().map(|runtime| runtime.clone()).unwrap_or_default();
    for (name, asset) in ASSETS.into_iter().chain(runtime) {
        if len != name.len() || unsafe { std::slice::from_raw_parts(path, len) } != name.as_bytes() {
            continue;
        }
        if name == DONATIONS && !LOADED.swap(true, Ordering::Relaxed) {
            crate::log("settings: donation artwork loaded");
        }
        // SAFETY: the host owns the returned Vec and frees it with this allocator.
        unsafe {
            let allocate: extern "C" fn(usize, usize) -> *mut u8 =
                core::mem::transmute(ALLOCATE.load(Ordering::Relaxed));
            let bytes = allocate(1, asset.len());
            core::ptr::copy_nonoverlapping(asset.as_ptr(), bytes, asset.len());
            sret.write(Loaded {
                capacity: asset.len(),
                bytes,
                len: asset.len(),
            });
        }
        return sret;
    }
    // SAFETY: the hook trampoline shares the asset loader's ABI.
    let mut trampoline = LOAD.load(Ordering::Acquire);
    // A renderer can enter the hook between patching the entry and publishing the trampoline.
    while trampoline == 0 {
        core::hint::spin_loop();
        trampoline = LOAD.load(Ordering::Acquire);
    }
    let original: unsafe extern "C" fn(*mut Loaded, *const u8, usize) -> *mut Loaded =
        unsafe { core::mem::transmute(trampoline) };
    unsafe { original(sret, path, len) }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn add(path: &'static str, bytes: &'static [u8]) {
    if let Ok(mut runtime) = RUNTIME.write() {
        runtime.push((path, bytes));
    }
}

pub fn prepare(image: &Image, allocator: usize) -> Result<(), String> {
    let loader = gpui::asset_loader(image)?;
    ALLOCATE.store(allocator, Ordering::Relaxed);
    // SAFETY: this is the native asset loader, matched by bundle identity and call shape.
    let hook = unsafe { Hook::install(loader, load as *const () as usize) }?;
    LOAD.store(hook.trampoline(), Ordering::Release);
    Ok(())
}
