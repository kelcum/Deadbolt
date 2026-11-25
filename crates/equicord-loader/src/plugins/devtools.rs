// Discord staff-gates devtools. On Ctrl+Shift+I we flip the real devtools flag
// (bit 0 of byte 5 of the settings record) so its own close and pop-out controls
// keep working. Addresses are build gb71ec80; re-derive on a Discord update.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use crate::hook::Hook;
use crate::image::Image;

#[link(name = "kernel32")]
extern "system" {
    fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> i32;
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(wnd: *mut c_void, pid: *mut u32) -> u32;
}

const RENDER_GATE_JE: usize = 0x143c54daf;
const BITFIELD_GETTER: usize = 0x143c54ac3;
const RECORD_RESOLVER: usize = 0x14e457410;

// Popout teardown branch: this `jne` skips the window close when the staff gate
// passes; forcing it unconditional keeps the detached devtools window open.
const POPOUT_CLOSE_JNE: usize = 0x143aabfad;

static PENDING: AtomicBool = AtomicBool::new(false);
static BITS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static RESOLVE: AtomicUsize = AtomicUsize::new(0);

extern "system" fn bitfield_detour(settings: *mut c_void) -> u64 {
    if PENDING.swap(false, Ordering::Relaxed) {
        let resolve: extern "system" fn(*mut c_void) -> *mut u8 =
            unsafe { std::mem::transmute(RESOLVE.load(Ordering::Relaxed)) };
        let record = resolve(settings);
        if !record.is_null() {
            // SAFETY: byte 5 of the settings record holds the devtools flag in bit 0;
            // the resolver returned a valid record, so the field is mapped.
            unsafe { *record.add(5) ^= 1 };
        }
    }
    let orig: extern "system" fn(*mut c_void) -> u64 =
        unsafe { std::mem::transmute(BITS_TRAMP.load(Ordering::Relaxed)) };
    orig(settings)
}

fn foreground_is_ours() -> bool {
    let mut pid = 0u32;
    // SAFETY: GetForegroundWindow may return null; GetWindowThreadProcessId tolerates it.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        pid == GetCurrentProcessId()
    }
}

pub fn enable(image: &Image) -> String {
    let name: Vec<u16> =
        OsStr::new("DISCORD_DESKTOP_DEVTOOLS_OPEN").encode_wide().chain(std::iter::once(0)).collect();
    let one: Vec<u16> = OsStr::new("1").encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: two null-terminated UTF-16 strings.
    unsafe { SetEnvironmentVariableW(name.as_ptr(), one.as_ptr()) };

    let je = image.base + (RENDER_GATE_JE - 0x140000000);
    if (image.read_i32(je) as u32) & 0xFFFF == 0x0F74 {
        // SAFETY: replacing the readiness je rel8 with two NOPs in the image's code.
        unsafe { image.write(je, &[0x90, 0x90]) };
    }

    let jne = image.base + (POPOUT_CLOSE_JNE - 0x140000000);
    let window = image.read_i32(jne - 2) as u32;
    if window & 0xFFFF == 0xC084 && (window >> 16) & 0xFF == 0x75 {
        // SAFETY: flipping the jne opcode to jmp (rel8 unchanged) in the image's code.
        unsafe { image.write(jne, &[0xEB]) };
    }

    RESOLVE.store(image.base + (RECORD_RESOLVER - 0x140000000), Ordering::Relaxed);
    let getter = image.base + (BITFIELD_GETTER - 0x140000000);
    // SAFETY: a wrapper over the settings getter; the detour matches its ABI.
    match unsafe { Hook::install(getter, bitfield_detour as *const () as usize) } {
        Ok(hook) => BITS_TRAMP.store(hook.trampoline(), Ordering::Relaxed),
        Err(err) => return format!("devtools: getter hook failed: {err}"),
    }

    std::thread::spawn(|| {
        let down = |k| unsafe { GetAsyncKeyState(k) as u16 & 0x8000 != 0 };
        let mut prev = false;
        loop {
            std::thread::sleep(Duration::from_millis(40));
            let i = down(0x49);
            if i && !prev && down(0x11) && down(0x10) && foreground_is_ours() {
                PENDING.store(true, Ordering::Relaxed);
            }
            prev = i;
        }
    });

    "devtools: Ctrl+Shift+I toggles devtools".to_owned()
}
