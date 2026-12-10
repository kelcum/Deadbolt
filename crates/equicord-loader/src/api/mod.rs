#[cfg(windows)]
pub mod actions;
#[cfg(any(windows, target_os = "linux"))]
pub mod channel_list;
#[cfg(any(windows, target_os = "linux"))]
pub mod chat_bar;
#[cfg(any(windows, target_os = "linux"))]
pub mod chrome;
#[cfg(windows)]
pub mod composer;
#[cfg(any(windows, target_os = "linux"))]
pub mod context_menu;
#[cfg(any(windows, target_os = "linux"))]
pub mod gateway;
#[cfg(any(windows, target_os = "linux"))]
pub mod guild_badges;
#[cfg(any(windows, target_os = "linux"))]
pub mod keybinds;
#[cfg(any(windows, target_os = "linux"))]
pub mod message_popover;
#[cfg(any(windows, target_os = "linux"))]
pub mod message_render;
#[cfg(any(windows, target_os = "linux"))]
pub mod notifications;
#[cfg(any(windows, target_os = "linux"))]
pub mod plugin_ui;
#[cfg(any(windows, target_os = "linux"))]
pub mod profiles;
#[cfg(any(windows, target_os = "linux"))]
pub mod recognition;
#[cfg(any(windows, target_os = "linux"))]
pub mod rest;
pub mod settings_model;
#[cfg(any(windows, target_os = "linux"))]
pub mod stores;
#[cfg(any(windows, target_os = "linux"))]
pub mod users;

#[cfg(windows)]
#[repr(C)]
pub struct Location {
    file: *const u8,
    len: usize,
    line: u32,
    col: u32,
}

// SAFETY: points at a static string.
#[cfg(windows)]
unsafe impl Sync for Location {}

#[cfg(windows)]
pub static LOCATION: Location = Location {
    file: "equicord".as_ptr(),
    len: 8,
    line: 1,
    col: 1,
};
