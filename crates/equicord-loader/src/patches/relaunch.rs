use core::sync::atomic::{AtomicBool, Ordering};

use crate::log;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
    fn WaitForSingleObject(handle: *mut core::ffi::c_void, milliseconds: u32) -> u32;
    fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
}

#[cfg(target_os = "linux")]
extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

#[cfg(windows)]
const PREVIOUS: &str = "EQUICORD_RELAUNCH_AFTER";

static REQUESTED: AtomicBool = AtomicBool::new(false);

// The patched Discord.exe loads us again, and waits in DllMain until this process is gone.
#[cfg(windows)]
pub fn request() {
    const WM_QUIT: u32 = 0x0012;
    if REQUESTED.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: the native button callback runs on Phoenix's message loop.
    let ui_thread = unsafe { GetCurrentThreadId() };
    // Starting a child on the UI thread can re-enter GPUI's event dispatch.
    std::thread::spawn(move || {
        let result = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .env(PREVIOUS, std::process::id().to_string())
                .spawn()
        });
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

#[cfg(windows)]
pub fn wait_for_previous() {
    const SYNCHRONIZE: u32 = 0x00100000;
    let Some(pid) = std::env::var(PREVIOUS).ok().and_then(|pid| pid.parse().ok()) else {
        return;
    };
    std::env::remove_var(PREVIOUS);
    // SAFETY: the handle is requested only for waiting and closed here.
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            WaitForSingleObject(handle, 30_000);
            CloseHandle(handle);
        }
    }
}

// LD_PRELOAD is inherited. An AppImage is started again from the image, since
// the running copy's mount or extracted folder goes away with this process.
#[cfg(target_os = "linux")]
pub fn request() {
    use std::os::unix::process::CommandExt;
    const SIGTERM: i32 = 15;
    if REQUESTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut command = std::process::Command::new("/bin/sh");
    command
        .args([
            "-c",
            "while kill -0 \"$0\" 2>/dev/null; do sleep 0.1; done; exec \"$@\"",
        ])
        .arg(std::process::id().to_string());
    match (std::env::var_os("APPIMAGE"), std::env::current_exe()) {
        (Some(appimage), _) => command.arg(appimage).arg("--appimage-extract-and-run"),
        (None, Ok(exe)) => command.arg(exe),
        (None, Err(error)) => {
            log(&format!("relaunch: {error}"));
            REQUESTED.store(false, Ordering::Relaxed);
            return;
        }
    };
    match command.args(std::env::args_os().skip(1)).process_group(0).spawn() {
        // SAFETY: Phoenix quits normally on SIGTERM.
        Ok(_) => unsafe {
            kill(std::process::id() as i32, SIGTERM);
        },
        Err(error) => {
            log(&format!("relaunch: {error}"));
            REQUESTED.store(false, Ordering::Relaxed);
        }
    }
}
