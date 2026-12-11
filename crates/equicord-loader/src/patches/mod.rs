#[cfg(windows)]
pub mod ctrl_q;
pub mod declared;
pub mod gate;
pub mod gateway;
#[cfg(windows)]
pub mod krisp;
#[cfg(target_os = "macos")]
pub mod macos_appkit;
#[cfg(any(windows, target_os = "macos"))]
pub mod messages;
pub mod native_plugins;
pub mod relaunch;
#[cfg(any(windows, target_os = "macos"))]
pub mod typing;
