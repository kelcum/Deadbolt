pub mod tabs;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::install;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::install;
