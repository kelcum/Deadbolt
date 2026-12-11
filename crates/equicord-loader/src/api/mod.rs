pub mod audio;
pub mod badges;
pub mod commands;
pub mod datastore;
pub mod extensions;
pub mod gateway;
pub mod local_net;
pub mod notices;
#[cfg(windows)]
pub mod header_bar;
pub mod notifications;
pub mod recognition;
pub mod rest;
pub mod settings_model;
pub mod state;
pub mod styles;
pub mod user_settings;
pub mod users;

// GPUI's `SharedString` (`&'static str` variant: tag = 0x18).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SharedString {
    tag: u64,
    ptr: *const u8,
    len: usize,
}

impl SharedString {
    pub fn new(text: &'static str) -> SharedString {
        SharedString {
            tag: 0x18,
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }
}
