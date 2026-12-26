//! Sets the window icon for Phoenix.

use std::ffi::c_void;
use std::sync::OnceLock;

use crate::patches::repatch::load_config::{BRANDING_ICON, BRANDING_RECORD};

pub(crate) mod title;

type Handle = *mut c_void;
type Event = extern "system" fn(Handle, u32, Handle, i32, i32, u32, u32);

const SHOW: u32 = 0x8002;
const SET_ICON: u32 = 0x0080;
// The original browser icon from Equicord, converted to a multi-size Windows icon.
const ICON: &[u8] = include_bytes!("../assets/equicord.ico");
static HANDLES: OnceLock<[usize; 2]> = OnceLock::new();

#[repr(C)]
struct Message {
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: [i32; 2],
    private: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateIconFromResourceEx(
        data: *const u8,
        len: u32,
        icon: i32,
        version: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Handle;
    fn DestroyIcon(icon: Handle) -> i32;
    fn EnumWindows(callback: extern "system" fn(Handle, isize) -> i32, data: isize) -> i32;
    fn GetWindowThreadProcessId(window: Handle, process: *mut u32) -> u32;
    fn GetWindow(window: Handle, relation: u32) -> Handle;
    fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
    fn IsWindowVisible(window: Handle) -> i32;
    fn PostMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
    fn SetWinEventHook(
        first: u32,
        last: u32,
        module: Handle,
        event: Event,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> Handle;
    fn UnhookWinEvent(hook: Handle) -> i32;
    fn GetMessageW(message: *mut Message, window: Handle, first: u32, last: u32) -> i32;
}

fn icon_image(icon: &[u8], size: u8) -> Option<&[u8]> {
    let count = u16::from_le_bytes(icon.get(4..6)?.try_into().ok()?) as usize;
    let entry = icon
        .get(6..6 + count * 16)?
        .as_chunks::<16>()
        .0
        .iter()
        .find(|entry| entry[0] == size)?;
    let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
    let start = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
    icon.get(start..start.checked_add(len)?)
}

extern "system" fn apply(window: Handle, _: isize) -> i32 {
    let Some(icons) = HANDLES.get() else { return 1 };
    let mut process = 0;
    // SAFETY: these APIs query the live HWND passed by Windows. WM_SETICON borrows the process-lifetime handles.
    unsafe {
        GetWindowThreadProcessId(window, &mut process);
        if process != std::process::id() || IsWindowVisible(window) == 0 {
            return 1;
        }
        let style = GetWindowLongPtrW(window, -20);
        if style & 0x80 != 0 || (style & 0x40000 == 0 && !GetWindow(window, 4).is_null()) {
            return 1;
        }
        for (size, &icon) in icons.iter().enumerate() {
            PostMessageW(window, SET_ICON, size, icon as isize);
        }
    }
    1
}

extern "system" fn shown(_: Handle, _: u32, window: Handle, object: i32, child: i32, _: u32, _: u32) {
    if object == 0 && child == 0 && !window.is_null() {
        apply(window, 0);
    }
}

pub(crate) fn start() {
    let Ok(exe) = std::env::current_exe() else { return };
    if !exe.with_file_name(BRANDING_RECORD).is_file() {
        return;
    }
    std::thread::spawn(move || {
        let custom = std::fs::read(exe.with_file_name(BRANDING_ICON)).ok();
        let create = |size| {
            let image = icon_image(custom.as_deref().unwrap_or(ICON), size)?;
            // SAFETY: the selected ICO entry is one complete icon image and remains valid during the call.
            let icon = unsafe {
                CreateIconFromResourceEx(
                    image.as_ptr(),
                    image.len() as u32,
                    1,
                    0x0003_0000,
                    size.into(),
                    size.into(),
                    0,
                )
            };
            (!icon.is_null()).then_some(icon)
        };
        let Some(small) = create(16) else {
            crate::log("taskbar icon: small icon could not be loaded");
            return;
        };
        let Some(big) = create(48) else {
            // SAFETY: the small icon was allocated above and has not been sent to any window.
            unsafe { DestroyIcon(small) };
            crate::log("taskbar icon: large icon could not be loaded");
            return;
        };
        // SAFETY: Windows delivers out-of-context window events on this thread while its message pump runs.
        let hook = unsafe { SetWinEventHook(SHOW, SHOW, std::ptr::null_mut(), shown, std::process::id(), 0, 0) };
        if hook.is_null() {
            // SAFETY: neither newly created icon has been sent to a window.
            unsafe {
                DestroyIcon(small);
                DestroyIcon(big);
            }
            crate::log("taskbar icon: window visibility hook could not be registered");
            return;
        }
        if HANDLES.set([small as usize, big as usize]).is_err() {
            // SAFETY: the hook and icon handles belong to this invocation and are unused.
            unsafe {
                UnhookWinEvent(hook);
                DestroyIcon(small);
                DestroyIcon(big);
            }
            return;
        }
        // SAFETY: EnumWindows invokes apply with application HWNDs. GetMessageW writes a Win32 MSG.
        unsafe {
            EnumWindows(apply, 0);
            let mut message = std::mem::MaybeUninit::uninit();
            while GetMessageW(message.as_mut_ptr(), std::ptr::null_mut(), 0, 0) > 0 {}
            UnhookWinEvent(hook);
        }
    });
}
