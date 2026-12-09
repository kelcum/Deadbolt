// Our load-config patch breaks Discord.exe's Authenticode signature, which Krisp
// checks. wintrust memory-maps the file to hash it, so we map that view copy-on-
// write and restore the original flags in the copy: hash matches, file untouched.

use std::collections::HashSet;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::RwLock;

use crate::utils::hook::{Hook, Trampoline};
use crate::utils::sys;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    fn GetFinalPathNameByHandleW(h: *mut c_void, buf: *mut u16, len: u32, flags: u32) -> u32;
}

const APP_DIR: u16 = 0x0200;
const PAGE_READONLY: u32 = 0x02;
const PAGE_WRITECOPY: u32 = 0x08;

type NtCreateSectionFn =
    unsafe extern "system" fn(*mut *mut c_void, u32, *mut c_void, *mut i64, u32, u32, *mut c_void) -> i32;
type NtMapViewFn = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
    usize,
    usize,
    *mut i64,
    *mut usize,
    u32,
    u32,
    u32,
) -> i32;

static CS_TRAMP: Trampoline<NtCreateSectionFn> = Trampoline::new();
static MV_TRAMP: Trampoline<NtMapViewFn> = Trampoline::new();
static DONE: AtomicBool = AtomicBool::new(false);
static FLAGS_OFFSET: AtomicU64 = AtomicU64::new(0);
static ORIGINAL_FLAGS: AtomicU32 = AtomicU32::new(0);
static SECTIONS: RwLock<Option<HashSet<usize>>> = RwLock::new(None);

enum HostFlags {
    Patched { at: u64, original: u16 },
    NotPatched,
    Unreadable,
}

fn host_flags() -> HostFlags {
    read_flags().unwrap_or(HostFlags::Unreadable)
}

// DependentLoadFlags file offset in Discord.exe and its value before our patch.
fn read_flags() -> Option<HostFlags> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(std::env::current_exe().ok()?).ok()?;
    let mut h = vec![0u8; 0x2000];
    f.read_exact(&mut h).ok()?;
    let g16 = |o: usize| u16::from_le_bytes(h[o..o + 2].try_into().unwrap());
    let g32 = |o: usize| u32::from_le_bytes(h[o..o + 4].try_into().unwrap());
    let pe = g32(0x3C) as usize;
    let num_sec = g16(pe + 6) as usize;
    let opt = pe + 24;
    let lc_rva = g32(opt + 112 + 10 * 8) as u64;
    if lc_rva == 0 {
        return Some(HostFlags::NotPatched);
    }
    let sec = opt + g16(pe + 20) as usize;
    let mut lc_off = None;
    for i in 0..num_sec {
        let o = sec + i * 40;
        let (vsize, vaddr, raw) = (g32(o + 8) as u64, g32(o + 12) as u64, g32(o + 20) as u64);
        if vaddr <= lc_rva && lc_rva < vaddr + vsize {
            lc_off = Some(raw + (lc_rva - vaddr));
            break;
        }
    }
    let off = lc_off? + 0x4E;
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut b = [0u8; 2];
    f.read_exact(&mut b).ok()?;
    let cur = u16::from_le_bytes(b);
    Some(match cur & APP_DIR {
        0 => HostFlags::NotPatched,
        _ => HostFlags::Patched {
            at: off,
            original: cur & !APP_DIR,
        },
    })
}

/// # Safety
///
/// `ptr` is null or points to a readable value.
unsafe fn read_or_zero<T: Copy + Default>(ptr: *const T) -> T {
    ptr.as_ref().copied().unwrap_or_default()
}

fn is_discord_exe(handle: *mut c_void) -> bool {
    let mut buf = [0u16; 600];
    // SAFETY: a valid buffer; a failed query returns 0 and we treat as not-Discord.
    let n = unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, 0) };
    if n == 0 || n as usize >= buf.len() {
        return false;
    }
    let path = OsString::from_wide(&buf[..n as usize]).to_string_lossy().to_lowercase();
    path.ends_with("discord.exe") || path.ends_with("discorddevelopment.exe")
}

extern "system" fn create_section_detour(
    section_handle: *mut *mut c_void,
    access: u32,
    object_attributes: *mut c_void,
    maximum_size: *mut i64,
    protect: u32,
    allocation: u32,
    file: *mut c_void,
) -> i32 {
    // Only an upgraded read-only Discord.exe section is tagged, so the later write
    // can only land on a copy-on-write page, never read-only or file-backed shared.
    let upgrade =
        !DONE.load(Ordering::Relaxed) && protect & 0xFF == PAGE_READONLY && !file.is_null() && is_discord_exe(file);
    let protect = if upgrade {
        protect & !0xFF | PAGE_WRITECOPY
    } else {
        protect
    };
    // SAFETY: set before the entry is patched.
    let orig = unsafe { CS_TRAMP.original() };
    let status = unsafe {
        orig(
            section_handle,
            access,
            object_attributes,
            maximum_size,
            protect,
            allocation,
            file,
        )
    };
    if status >= 0 && upgrade && !section_handle.is_null() {
        let section = unsafe { *section_handle } as usize;
        SECTIONS
            .write()
            .unwrap()
            .get_or_insert_with(HashSet::new)
            .insert(section);
    }
    status
}

extern "system" fn map_view_detour(
    section: *mut c_void,
    process: *mut c_void,
    base: *mut *mut c_void,
    zero_bits: usize,
    commit: usize,
    section_offset: *mut i64,
    view_size: *mut usize,
    inherit: u32,
    allocation: u32,
    protect: u32,
) -> i32 {
    // Copy-on-write only the one view that will cover our byte; wintrust maps the
    // file in hundreds of chunks and upgrading them all makes the hash crawl.
    let off = FLAGS_OFFSET.load(Ordering::Relaxed);
    // SAFETY: NtMapViewOfSection's in-out arguments are null or point to their values.
    let (start, want) = unsafe { (read_or_zero(section_offset) as u64, read_or_zero(view_size) as u64) };
    let covers = !DONE.load(Ordering::Relaxed)
        && protect & 0xFF == PAGE_READONLY
        && start <= off
        && (want == 0 || off + 2 <= start + want)
        && SECTIONS
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|s| s.contains(&(section as usize)));
    let protect = if covers {
        protect & !0xFF | PAGE_WRITECOPY
    } else {
        protect
    };
    // SAFETY: set before the entry is patched.
    let orig = unsafe { MV_TRAMP.original() };
    let status = unsafe {
        orig(
            section,
            process,
            base,
            zero_bits,
            commit,
            section_offset,
            view_size,
            inherit,
            allocation,
            protect,
        )
    };
    if status >= 0 && covers && !base.is_null() {
        // SAFETY: as above, after the call.
        let size = unsafe { read_or_zero(view_size) } as u64;
        if off + 2 <= start + size {
            let addr = unsafe { *base } as usize + (off - start) as usize;
            let bytes = (ORIGINAL_FLAGS.load(Ordering::Relaxed) as u16).to_le_bytes();
            // SAFETY: the view is copy-on-write, so this restores the original flags
            // in a private page copy; both bytes are inside the view.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, 2) };
            DONE.store(true, Ordering::Relaxed);
        }
    }
    status
}

pub fn install() -> String {
    let (off, orig) = match host_flags() {
        HostFlags::Patched { at, original } => (at, original),
        HostFlags::NotPatched | HostFlags::Unreadable => {
            return "krisp: host signature intact; spoof not needed".to_owned()
        }
    };
    FLAGS_OFFSET.store(off, Ordering::Relaxed);
    ORIGINAL_FLAGS.store(orig as u32, Ordering::Relaxed);

    let nt = sys::wide("ntdll.dll");
    // SAFETY: a null-terminated module name; ntdll is always loaded.
    let ntdll = unsafe { GetModuleHandleW(nt.as_ptr()) };
    if ntdll.is_null() {
        return "krisp: ntdll unavailable".to_owned();
    }
    // SAFETY: GetProcAddress for known ntdll exports.
    let create = unsafe { GetProcAddress(ntdll, c"NtCreateSection".as_ptr().cast()) as usize };
    let map = unsafe { GetProcAddress(ntdll, c"NtMapViewOfSection".as_ptr().cast()) as usize };
    if create == 0 || map == 0 {
        return "krisp: section calls not found".to_owned();
    }
    // SAFETY: both have relocatable syscall-stub prologues; detours match their ABI.
    let cs = unsafe { Hook::install(create, &CS_TRAMP, create_section_detour) };
    let mv = unsafe { Hook::install(map, &MV_TRAMP, map_view_detour) };
    match (cs, mv) {
        (Ok(_), Ok(_)) => {
            format!("krisp: section-hash spoof installed (flags {orig:#06x} at {off:#x})")
        }
        (c, m) => format!("krisp: hook failed (create={:?} map={:?})", c.err(), m.err()),
    }
}
