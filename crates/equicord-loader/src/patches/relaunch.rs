// Ctrl+R persistence: Discord restarts via a helper it spawns that relaunches
// ZED_RESTART_EXECUTABLE; we hook CreateProcessW and repoint that at our injector.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;

use crate::log;
use crate::utils::hook::{self, Hook};

type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> i32;
    fn GetModuleHandleExW(flags: u32, addr: *const c_void, module: *mut Handle) -> i32;
    fn GetModuleFileNameW(module: Handle, filename: *mut u16, size: u32) -> u32;
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
}

type CreateProcessWFn = unsafe extern "system" fn(
    *const u16,
    *mut u16,
    *const c_void,
    *const c_void,
    i32,
    u32,
    *const c_void,
    *const u16,
    *const c_void,
    *mut c_void,
) -> i32;

static TRAMP: AtomicUsize = AtomicUsize::new(0);
static REQUESTED: AtomicBool = AtomicBool::new(false);

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn command_line(p: *const u16) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let mut len = 0usize;
    // SAFETY: lpCommandLine is a null-terminated UTF-16 string.
    unsafe {
        while *p.add(len) != 0 {
            len += 1;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)))
    }
}

fn injector_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("EQUICORD_INJECTOR") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    let mut module: Handle = std::ptr::null_mut();
    // SAFETY: our own function address locates the module we are loaded in.
    if unsafe {
        GetModuleHandleExW(
            FROM_ADDRESS | UNCHANGED_REFCOUNT,
            injector_path as *const c_void,
            &mut module,
        )
    } == 0
    {
        return None;
    }
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let exe = PathBuf::from(OsString::from_wide(&buf[..n])).with_file_name("equicord-inject.exe");
    exe.exists().then_some(exe)
}

pub fn request() {
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    const WM_QUIT: u32 = 0x0012;
    let Some(injector) = injector_path() else {
        log("relaunch: injector not found");
        return;
    };
    if REQUESTED.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: the native button callback runs on Phoenix's message loop.
    let ui_thread = unsafe { GetCurrentThreadId() };
    // Starting a child on the UI thread can re-enter GPUI's event dispatch.
    std::thread::spawn(move || {
        let result = std::process::Command::new(injector)
            .args(["--relaunch", &std::process::id().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        match result {
            Ok(mut child) => {
                // SAFETY: WM_QUIT is a thread message and carries no pointers.
                if unsafe { PostThreadMessageW(ui_thread, WM_QUIT, 0, 0) } == 0 {
                    log(&format!("relaunch: {}", std::io::Error::last_os_error()));
                    let _ = child.kill();
                    let _ = child.wait();
                    REQUESTED.store(false, Ordering::Relaxed);
                }
            }
            Err(error) => {
                log(&format!("relaunch: {error}"));
                REQUESTED.store(false, Ordering::Relaxed);
            }
        }
    });
}

fn redirect(environment: *const c_void) {
    let Some(injector) = injector_path() else {
        log("relaunch: injector not found (set EQUICORD_INJECTOR); passing through");
        return;
    };
    if !environment.is_null() {
        // An explicit env block may not carry our env change; pass through for now.
        log("relaunch: explicit env block, redirect may not apply");
    }
    let name = wide(OsStr::new("ZED_RESTART_EXECUTABLE"));
    let value = wide(injector.as_os_str());
    let args = wide(OsStr::new("ZED_RESTART_ARGUMENTS"));
    let empty = wide(OsStr::new(""));
    // SAFETY: four null-terminated UTF-16 strings; the helper inherits this env.
    let ok = unsafe {
        SetEnvironmentVariableW(name.as_ptr(), value.as_ptr()) != 0
            && SetEnvironmentVariableW(args.as_ptr(), empty.as_ptr()) != 0
    };
    if ok {
        log(&format!("relaunch: redirected to {}", injector.display()));
    } else {
        log("relaunch: SetEnvironmentVariableW failed; passing through");
    }
}

extern "system" fn detour(
    application: *const u16,
    command_line_ptr: *mut u16,
    proc_attrs: *const c_void,
    thread_attrs: *const c_void,
    inherit: i32,
    flags: u32,
    environment: *const c_void,
    directory: *const u16,
    startup: *const c_void,
    info: *mut c_void,
) -> i32 {
    if let Some(cmd) = command_line(command_line_ptr) {
        if cmd.contains("ZED_RESTART") {
            log(&format!("relaunch: helper spawn {cmd}"));
            redirect(environment);
        }
    }
    // SAFETY: the trampoline is the relocated original CreateProcessW; identical ABI.
    let orig: CreateProcessWFn = unsafe { std::mem::transmute(hook::trampoline(&TRAMP)) };
    unsafe {
        orig(
            application,
            command_line_ptr,
            proc_attrs,
            thread_attrs,
            inherit,
            flags,
            environment,
            directory,
            startup,
            info,
        )
    }
}

pub fn install() {
    // SAFETY: resolving an exported function by name from a loaded module.
    let kernel32 = unsafe { GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr()) };
    let target = unsafe { GetProcAddress(kernel32, c"CreateProcessW".as_ptr().cast()) } as usize;
    if target == 0 {
        log("relaunch: CreateProcessW not found");
        return;
    }
    // SAFETY: CreateProcessW begins a relocatable prologue; the detour shares its ABI.
    match unsafe { Hook::install(target, detour as *const () as usize) } {
        Ok(hook) => {
            TRAMP.store(hook.trampoline(), Ordering::Release);
            log(&format!("relaunch: CreateProcessW hook at {target:#x}"));
        }
        Err(err) => log(&format!("relaunch: CreateProcessW hook failed: {err}")),
    }
}
