#[cfg(any(windows, target_os = "linux"))]
pub mod gateway;
#[cfg(any(windows, target_os = "linux"))]
pub mod notifications;
#[cfg(any(windows, target_os = "linux"))]
pub mod recognition;
#[cfg(any(windows, target_os = "linux"))]
pub mod rest;
pub mod settings_model;
#[cfg(any(windows, target_os = "linux"))]
pub mod users;
