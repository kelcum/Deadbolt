use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::utils::hook::Hook;
#[cfg(windows)]
use crate::utils::image::Image;

pub const DONATIONS: &str = "equicord/settings/donations.svg";
pub const CONTRIBUTIONS: &str = "equicord/settings/contributions.svg";
pub const DONOR_EMOJI: &str = "equicord/settings/donor.png";
pub const VENCORD_EMOJI: &str = "equicord/settings/vencord-donor.png";
pub const CONTRIBUTOR_EMOJI: &str = "equicord/settings/contributor.png";
pub const RESTART: &str = "equicord/settings/restart.svg";
pub const FOLDER: &str = "equicord/settings/folder.svg";
pub const GITHUB: &str = "equicord/settings/github.svg";
// Equicord SpecialCard artwork from sticker 1311070116305436712, wrapped for GPUI.
static ASSETS: [(&str, &[u8]); 8] = [
    (DONATIONS, include_bytes!("../assets/donation-pattern.svg")),
    (CONTRIBUTIONS, include_bytes!("../assets/contribution-pattern.svg")),
    (DONOR_EMOJI, include_bytes!("../assets/donor-emoji.png")),
    (VENCORD_EMOJI, include_bytes!("../assets/vencord-donor-emoji.png")),
    (CONTRIBUTOR_EMOJI, include_bytes!("../assets/contributor-emoji.png")),
    (RESTART, include_bytes!("../assets/restart-icon.svg")),
    (FOLDER, include_bytes!("../assets/folder-icon.svg")),
    (GITHUB, include_bytes!("../assets/github-icon.svg")),
];
static LOAD: AtomicUsize = AtomicUsize::new(0);
static ALLOCATE: AtomicUsize = AtomicUsize::new(0);
static LOADED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct Loaded {
    capacity: usize,
    bytes: *mut u8,
    len: usize,
}

#[cfg(windows)]
#[repr(C)]
struct RuntimeFunction {
    begin: u32,
    end: u32,
    unwind: u32,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn RtlLookupFunctionEntry(ip: u64, base: *mut u64, history: *mut core::ffi::c_void)
        -> *const RuntimeFunction;
}

unsafe extern "C" fn load(sret: *mut Loaded, path: *const u8, len: usize) -> *mut Loaded {
    for (name, asset) in ASSETS {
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
            sret.write(Loaded { capacity: asset.len(), bytes, len: asset.len() });
        }
        return sret;
    }
    // SAFETY: the hook trampoline shares the asset loader's Win64 ABI.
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

#[cfg(windows)]
pub fn prepare(image: &Image, allocator: usize) -> Result<(), String> {
    const FIRST_ASSET: &[u8] = b"features_ui/active-developer.svg";
    const LOADER_PROLOGUE: &[u8] = &[0x55, 0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC];
    let mut loaders = Vec::new();
    for path in image.find(FIRST_ASSET) {
        let mut record = Vec::from(path.to_le_bytes());
        record.extend(FIRST_ASSET.len().to_le_bytes());
        record.extend(0usize.to_le_bytes());
        for record in image.find(&record) {
            for bundle in image.find(&record.to_le_bytes()) {
                for site in image.lea_refs(bundle) {
                    let mut base = 0;
                    // SAFETY: the lookup only reads the host's registered unwind metadata.
                    let function = unsafe { RtlLookupFunctionEntry(site as u64, &mut base, core::ptr::null_mut()) };
                    if !function.is_null() && base as usize == image.base {
                        let start = image.base + unsafe { (*function).begin } as usize;
                        if image.read(start, LOADER_PROLOGUE.len()) == Some(LOADER_PROLOGUE) {
                            loaders.push(start);
                        }
                    }
                }
            }
        }
    }
    loaders.sort_unstable();
    loaders.dedup();
    let [loader] = loaders.as_slice() else {
        return Err("native artwork asset loader not unique".to_owned());
    };
    ALLOCATE.store(allocator, Ordering::Relaxed);
    // SAFETY: this is the native asset loader, matched by bundle identity and function shape.
    let hook = unsafe { Hook::install(*loader, load as *const () as usize) }?;
    LOAD.store(hook.trampoline(), Ordering::Release);
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn prepare(base: usize, allocator: usize) -> Result<(), String> {
    ALLOCATE.store(allocator, Ordering::Relaxed);
    let hook = unsafe { Hook::install(base + 0x12afb4f2, load as *const () as usize) }?;
    LOAD.store(hook.trampoline(), Ordering::Release);
    Ok(())
}
