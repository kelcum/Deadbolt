#[cfg(windows)]
pub mod channel_list;
#[cfg(windows)]
pub mod chat_bar;
#[cfg(windows)]
pub mod context_menus;
#[cfg(windows)]
pub mod ctrl_q;
#[cfg(any(windows, target_os = "linux"))]
pub mod declared;
pub mod gate;
#[cfg(any(windows, target_os = "linux"))]
pub mod gateway;
#[cfg(windows)]
pub mod header_bar;
#[cfg(any(windows, target_os = "linux"))]
pub mod input;
#[cfg(windows)]
pub mod krisp;
#[cfg(windows)]
pub mod member_list;
#[cfg(windows)]
pub mod message_popover;
#[cfg(windows)]
pub mod message_render;
#[cfg(windows)]
pub mod messages;
#[cfg(windows)]
pub mod profiles;
#[cfg(any(windows, target_os = "linux"))]
pub mod relaunch;
#[cfg(windows)]
pub mod server_list;
#[cfg(any(windows, target_os = "linux"))]
pub mod themes;
#[cfg(windows)]
pub mod typing;
#[cfg(windows)]
pub mod user_area;
