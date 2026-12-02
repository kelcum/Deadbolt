// version.dll stand-in: installed as version.dll next to Discord.exe, we export
// every version.dll function and forward each to the real System32 version.dll.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

fn real(name: &[u8]) -> *const c_void {
    static VER: OnceLock<usize> = OnceLock::new();
    let module = *VER.get_or_init(|| {
        let path: Vec<u16> = OsStr::new(r"C:\Windows\System32\version.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: a null-terminated path to the real version.dll.
        unsafe { LoadLibraryW(path.as_ptr()) as usize }
    });
    // SAFETY: name is a null-terminated export of the loaded version.dll.
    unsafe { GetProcAddress(module as *mut c_void, name.as_ptr()) }
}

macro_rules! forward {
    ($name:ident ( $($arg:ident : $ty:ty),* $(,)? ) -> $ret:ty) => {
        #[no_mangle]
        pub extern "system" fn $name($($arg: $ty),*) -> $ret {
            // SAFETY: forwarding the exact ABI to the real export.
            let f: extern "system" fn($($ty),*) -> $ret =
                unsafe { std::mem::transmute(real(concat!(stringify!($name), "\0").as_bytes())) };
            f($($arg),*)
        }
    };
}

forward!(GetFileVersionInfoA(a: *const u8, b: u32, c: u32, d: *mut c_void) -> i32);
forward!(GetFileVersionInfoByHandle(a: u32, b: *mut c_void, c: u32, d: *mut c_void) -> i32);
forward!(GetFileVersionInfoExA(a: u32, b: *const u8, c: u32, d: u32, e: *mut c_void) -> i32);
forward!(GetFileVersionInfoExW(a: u32, b: *const u16, c: u32, d: u32, e: *mut c_void) -> i32);
forward!(GetFileVersionInfoSizeA(a: *const u8, b: *mut u32) -> u32);
forward!(GetFileVersionInfoSizeExA(a: u32, b: *const u8, c: *mut u32) -> u32);
forward!(GetFileVersionInfoSizeExW(a: u32, b: *const u16, c: *mut u32) -> u32);
forward!(GetFileVersionInfoSizeW(a: *const u16, b: *mut u32) -> u32);
forward!(GetFileVersionInfoW(a: *const u16, b: u32, c: u32, d: *mut c_void) -> i32);
forward!(
    VerFindFileA(
        a: u32,
        b: *const u8,
        c: *const u8,
        d: *const u8,
        e: *mut u8,
        f: *mut u32,
        g: *mut u8,
        h: *mut u32,
    ) -> u32
);
forward!(
    VerFindFileW(
        a: u32,
        b: *const u16,
        c: *const u16,
        d: *const u16,
        e: *mut u16,
        f: *mut u32,
        g: *mut u16,
        h: *mut u32,
    ) -> u32
);
forward!(
    VerInstallFileA(
        a: u32,
        b: *const u8,
        c: *const u8,
        d: *const u8,
        e: *const u8,
        f: *const u8,
        g: *mut u8,
        h: *mut u32,
    ) -> u32
);
forward!(
    VerInstallFileW(
        a: u32,
        b: *const u16,
        c: *const u16,
        d: *const u16,
        e: *const u16,
        f: *const u16,
        g: *mut u16,
        h: *mut u32,
    ) -> u32
);
forward!(VerLanguageNameA(a: u32, b: *mut u8, c: u32) -> u32);
forward!(VerLanguageNameW(a: u32, b: *mut u16, c: u32) -> u32);
forward!(VerQueryValueA(a: *const c_void, b: *const u8, c: *mut *mut c_void, d: *mut u32) -> i32);
forward!(VerQueryValueW(a: *const c_void, b: *const u16, c: *mut *mut c_void, d: *mut u32) -> i32);
