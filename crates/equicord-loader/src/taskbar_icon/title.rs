use std::collections::HashMap;
use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering};

use super::{
    EnumWindows, GetMessageW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, Handle, Message, SHOW,
    SetWinEventHook, UnhookWinEvent,
};
use crate::api::settings_model;

const DESTROY: u32 = 0x8001;
const NAME_CHANGE: u32 = 0x800c;
const REFRESH: u32 = 0x8000;
const UPDATE: u32 = 0x8001;
static THREAD: AtomicU32 = AtomicU32::new(0);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowTextW(window: Handle, text: *mut u16, length: i32) -> i32;
    fn SetWindowTextW(window: Handle, text: *const u16) -> i32;
    fn PeekMessageW(message: *mut Message, window: Handle, first: u32, last: u32, flags: u32) -> i32;
    fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
}

#[derive(Default)]
struct Titles {
    applied: HashMap<usize, (String, String)>,
}

impl Titles {
    fn update(&mut self, window: Handle, prefix: &str) {
        let mut process = 0;
        let mut buffer = [0u16; 4096];
        // SAFETY: Windows validates the handle. Both output buffers live through their calls.
        let length = unsafe {
            GetWindowThreadProcessId(window, &mut process);
            if process != std::process::id()
                || GetWindowLongPtrW(window, -16) & 0x40000000 != 0
                || GetWindowLongPtrW(window, -20) & 0x80 != 0
                || !GetWindow(window, 4).is_null()
            {
                return;
            }
            GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32)
        };
        if length <= 0 || length as usize == buffer.len() - 1 {
            return;
        }
        let Ok(current) = String::from_utf16(&buffer[..length as usize]) else {
            return;
        };
        let key = window as usize;
        let original = self
            .applied
            .get(&key)
            .filter(|(_, shown)| *shown == current)
            .map_or(current.as_str(), |(title, _)| title.as_str());
        let next = if prefix.is_empty() {
            original.to_owned()
        } else if matches!(
            original,
            "Discord" | "Discord Canary" | "Discord PTB" | "Discord Development" | "Discord Phoenix"
        ) {
            prefix.to_owned()
        } else if let Some(rest) = original.strip_prefix("Discord | ") {
            format!("{prefix} | {rest}")
        } else if let Some(rest) = original.strip_prefix("Discord - ") {
            format!("{prefix} - {rest}")
        } else {
            self.applied.remove(&key);
            return;
        };
        if next == current {
            return;
        }
        let wide: Vec<u16> = next.encode_utf16().chain([0]).collect();
        if wide.len() >= buffer.len() || next.contains('\0') {
            return;
        }
        // SAFETY: The caption is nul terminated and lives until SetWindowTextW returns.
        if unsafe { SetWindowTextW(window, wide.as_ptr()) } != 0 {
            if prefix.is_empty() {
                self.applied.remove(&key);
            } else {
                self.applied.insert(key, (original.to_owned(), next));
            }
        }
    }
}

extern "system" fn changed(_: Handle, event: u32, window: Handle, object: i32, child: i32, _: u32, _: u32) {
    if object == 0 && child == 0 && !window.is_null() {
        // SAFETY: The event thread revalidates the HWND before use.
        unsafe { PostThreadMessageW(THREAD.load(Ordering::Acquire), UPDATE, window as usize, event as isize) };
    }
}

extern "system" fn enumerate(window: Handle, _: isize) -> i32 {
    let mut process = 0;
    // SAFETY: EnumWindows passes a window handle and the process output is writable.
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    if process == std::process::id() {
        changed(std::ptr::null_mut(), SHOW, window, 0, 0, 0, 0);
    }
    1
}

pub(crate) fn install() {
    fn refresh(key: &str) {
        static START: Once = Once::new();
        if !matches!(key, "plugins.Title.enabled" | "plugins.Title.title") {
            return;
        }
        if settings_model::get("plugins.Title.enabled") {
            START.call_once(|| {
                std::thread::spawn(run);
            });
        }
        let thread = THREAD.load(Ordering::Acquire);
        if thread != 0 {
            // SAFETY: The private refresh message carries no pointers.
            unsafe { PostThreadMessageW(thread, REFRESH, 0, 0) };
        }
    }
    settings_model::on_change(refresh);
    refresh("plugins.Title.enabled");
}

fn run() {
    let mut titles = Titles::default();
    let mut hooks = Vec::new();
    let mut prefix = String::new();
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    // SAFETY: PeekMessage creates this worker's queue. GetMessage initializes the message on success.
    unsafe {
        PeekMessageW(message.as_mut_ptr(), std::ptr::null_mut(), 0, 0, 0);
        let thread = GetCurrentThreadId();
        THREAD.store(thread, Ordering::Release);
        PostThreadMessageW(thread, REFRESH, 0, 0);
        while GetMessageW(message.as_mut_ptr(), std::ptr::null_mut(), 0, 0) > 0 {
            let msg = message.assume_init_ref();
            match msg.message {
                REFRESH => {
                    prefix = if settings_model::get("plugins.Title.enabled") {
                        settings_model::value("plugins.Title.title")
                            .and_then(|v| v.as_str().map(str::to_owned))
                            .unwrap_or_else(|| "Equicord".to_owned())
                    } else {
                        String::new()
                    };
                    if prefix.is_empty() {
                        for hook in hooks.drain(..) {
                            UnhookWinEvent(hook);
                        }
                        for window in titles.applied.keys().copied().collect::<Vec<_>>() {
                            titles.update(window as Handle, "");
                        }
                        titles.applied.clear();
                        continue;
                    }
                    if hooks.is_empty() {
                        for event in [DESTROY, SHOW, NAME_CHANGE] {
                            let hook =
                                SetWinEventHook(event, event, std::ptr::null_mut(), changed, std::process::id(), 0, 0);
                            if !hook.is_null() {
                                hooks.push(hook);
                            }
                        }
                    }
                    EnumWindows(enumerate, 0);
                }
                UPDATE if msg.lparam == DESTROY as isize => {
                    titles.applied.remove(&msg.wparam);
                }
                UPDATE if !prefix.is_empty() => titles.update(msg.wparam as Handle, &prefix),
                _ => {}
            }
        }
        THREAD.store(0, Ordering::Release);
        for hook in hooks {
            UnhookWinEvent(hook);
        }
    }
}

#[cfg(test)]
#[test]
fn title_tracks_a_hidden_windows_caption_and_restores_only_its_own_changes() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: Handle,
        ) -> Handle;
        fn DestroyWindow(window: Handle) -> i32;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let null = std::ptr::null_mut();
    let mut titles = Titles::default();
    // SAFETY: This thread creates and owns the hidden static control. All strings live through their calls.
    unsafe {
        let window = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("Discord").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null,
            null,
            null,
            null,
        );
        assert!(!window.is_null());
        let caption = || {
            let mut buffer = [0u16; 128];
            let length = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32);
            String::from_utf16(&buffer[..length as usize]).unwrap()
        };
        titles.update(window, "Equicord");
        titles.update(window, "Equicord");
        assert_eq!(caption(), "Equicord");
        SetWindowTextW(window, wide("Discord | #test").as_ptr());
        titles.update(window, "Equicord");
        assert_eq!(caption(), "Equicord | #test");
        titles.update(window, "Test 🔔");
        assert_eq!(caption(), "Test 🔔 | #test");
        titles.update(window, "");
        assert_eq!(caption(), "Discord | #test");
        titles.update(window, "Equicord");
        SetWindowTextW(window, wide("Other window").as_ptr());
        titles.update(window, "");
        assert_eq!(caption(), "Other window");
        DestroyWindow(window);
    }
}
