use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::sync::OnceLock;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

const MEDIA_LIBRARY: &str = "discord_media_core.dll";
static ON_MEDIA_LIBRARY: OnceLock<fn(usize, usize) -> String> = OnceLock::new();

#[repr(C)]
struct UnicodeString {
    length: u16,
    _maximum_length: u16,
    buffer: *const u16,
}

#[repr(C)]
struct LoadedDll {
    _flags: u32,
    _full_name: *const UnicodeString,
    base_name: *const UnicodeString,
    base: usize,
    size: u32,
}

type DllNotificationFn = unsafe extern "system" fn(u32, *const LoadedDll, *mut c_void);
type LdrRegisterDllNotificationFn =
    unsafe extern "system" fn(u32, DllNotificationFn, *mut c_void, *mut *mut c_void) -> i32;

unsafe extern "system" fn media_library_loaded(reason: u32, data: *const LoadedDll, _context: *mut c_void) {
    const LOADED: u32 = 1;
    let Some(on_load) = ON_MEDIA_LIBRARY.get().filter(|_| reason == LOADED && !data.is_null()) else {
        return;
    };
    // SAFETY: the loader passes a valid record whose name buffer holds `length` bytes.
    let (name, base, size) = unsafe {
        let data = &*data;
        let name = &*data.base_name;
        let units = std::slice::from_raw_parts(name.buffer, usize::from(name.length / 2));
        (OsString::from_wide(units), data.base, data.size as usize)
    };
    if name.to_string_lossy().eq_ignore_ascii_case(MEDIA_LIBRARY) {
        crate::log(&format!("BlockKrisp: {}", on_load(base, size)));
    }
}

// The media engine may load its library after startup, so `on_load` runs now or when it maps.
pub fn watch_media_library(on_load: fn(usize, usize) -> String) -> String {
    let name: Vec<u16> = MEDIA_LIBRARY.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a null-terminated module name.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) } as usize;
    if module != 0 {
        // SAFETY: a loaded module's headers are mapped; SizeOfImage sits 0x50 past the PE signature.
        let size = unsafe {
            let pe = std::ptr::read_unaligned((module + 0x3c) as *const u32) as usize;
            std::ptr::read_unaligned((module + pe + 0x50) as *const u32) as usize
        };
        return on_load(module, size);
    }
    if ON_MEDIA_LIBRARY.set(on_load).is_err() {
        return format!("{MEDIA_LIBRARY} is already watched");
    }
    let nt: Vec<u16> = "ntdll.dll".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a null-terminated module name; ntdll is always loaded.
    let ntdll = unsafe { GetModuleHandleW(nt.as_ptr()) };
    if ntdll.is_null() {
        return "ntdll unavailable".to_owned();
    }
    // SAFETY: GetProcAddress for a known ntdll export.
    let register = unsafe { GetProcAddress(ntdll, c"LdrRegisterDllNotification".as_ptr().cast()) } as usize;
    if register == 0 {
        return "LdrRegisterDllNotification not found".to_owned();
    }
    // SAFETY: the export has this signature, the callback lives for the whole process.
    let register: LdrRegisterDllNotificationFn = unsafe { std::mem::transmute(register) };
    let mut cookie = std::ptr::null_mut();
    // SAFETY: valid callback and out pointer; the registration is never removed.
    let status = unsafe { register(0, media_library_loaded, std::ptr::null_mut(), &mut cookie) };
    if status < 0 {
        return format!("DLL notification refused ({status:#x})");
    }
    format!("waiting for {MEDIA_LIBRARY}")
}
