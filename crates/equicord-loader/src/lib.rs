mod api;
#[cfg(any(windows, target_os = "linux"))]
mod bridge;
#[cfg(any(windows, target_os = "linux"))]
mod components;
mod patches;
#[cfg(any(windows, target_os = "linux"))]
mod plugins;
#[cfg(windows)]
mod proxy;
mod utils;

use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::utils::image::Image;

fn on_attach() {
    let host = Image::host();
    #[cfg(any(windows, target_os = "linux"))]
    plugins::register_native();
    let mut status = vec![host
        .as_ref()
        .map_or_else(|| "gate: host image not found".to_owned(), patches::gate::open)];
    #[cfg(any(windows, target_os = "linux"))]
    status.extend(host.as_ref().map(bridge::patch_builtins).unwrap_or_default());
    #[cfg(windows)]
    status.push(host.as_ref().map_or_else(
        || "devtools: host image not found".to_owned(),
        plugins::devtools::enable,
    ));
    #[cfg(any(windows, target_os = "linux"))]
    status.push(
        host.as_ref()
            .map_or_else(|| "gateway: host image not found".to_owned(), patches::gateway::install),
    );
    #[cfg(windows)]
    status.push(
        host.as_ref()
            .map_or_else(|| "rest: host image not found".to_owned(), api::rest::install),
    );
    #[cfg(windows)]
    status.push(
        host.as_ref()
            .map_or_else(|| "typing: host image not found".to_owned(), patches::typing::install),
    );
    #[cfg(windows)]
    status.push(host.as_ref().map_or_else(
        || "messages: host image not found".to_owned(),
        patches::messages::install,
    ));
    // Install the sidebar before Phoenix can open settings.
    #[cfg(any(windows, target_os = "linux"))]
    let settings = host.as_ref().map(components::settings::install);
    #[cfg(any(windows, target_os = "linux"))]
    if let (Some(host), true) = (&host, plugins::build_expiry::PLUGIN.enabled()) {
        status.push(plugins::build_expiry::disable(host));
    }
    std::thread::spawn(move || {
        log(&format!(
            "loaded into {}",
            std::env::current_exe().map_or_else(|_| "the host".into(), |p| p.display().to_string())
        ));
        log(&format!(
            "Equicord {} on {} {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        for line in status {
            log(&line);
        }
        log(&utils::hook::self_test());
        #[cfg(any(windows, target_os = "linux"))]
        {
            match &settings {
                Some(Ok(_)) => {
                    log("settings: Equicord section installed");
                    api::recognition::start();
                }
                Some(Err(err)) => log(&format!("settings: {err}")),
                None => {}
            }
            log(&plugins::notrack::install());
            bridge::start();
        }
        #[cfg(windows)]
        {
            log(&patches::krisp::install());
            patches::relaunch::install();
            patches::ctrl_q::install();
        }
        #[cfg(any(windows, target_os = "linux"))]
        if let (Some(host), Some(Ok(developer_mode))) = (host, settings) {
            if let Err(err) = components::gpui::prepare(&host, developer_mode) {
                log(&format!("settings: GPUI controls unavailable: {err}"));
            }
        }
    });
}

#[cfg(windows)]
#[no_mangle]
pub extern "system" fn DllMain(_module: *mut std::ffi::c_void, reason: u32, _reserved: *mut std::ffi::c_void) -> i32 {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        if first_loader_in_this_process() {
            on_attach();
        } else {
            std::thread::spawn(|| log("already loaded into this process, the second copy stays idle"));
        }
    }
    1
}

#[cfg(windows)]
fn first_loader_in_this_process() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attributes: *const std::ffi::c_void, owned: i32, name: *const u16) -> *mut std::ffi::c_void;
        fn GetLastError() -> u32;
    }
    const ERROR_ALREADY_EXISTS: u32 = 183;
    let name: Vec<u16> = format!("Local\\Equicord-loader-{}\0", std::process::id())
        .encode_utf16()
        .collect();
    // SAFETY: the name is null-terminated, and the handle is kept open for the life of the process on purpose.
    unsafe {
        CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn only_the_first_loader_in_a_process_attaches() {
        assert!(super::first_loader_in_this_process());
        assert!(!super::first_loader_in_this_process());
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[used]
#[link_section = ".init_array"]
static CTOR: extern "C" fn() = {
    extern "C" fn ctor() {
        #[cfg(target_os = "linux")]
        if !std::env::current_exe().is_ok_and(|path| path.file_name().is_some_and(|name| name == "discord-phoenix")) {
            return;
        }
        on_attach();
    }
    ctor
};

#[cfg(target_os = "macos")]
#[used]
#[link_section = "__DATA,__mod_init_func"]
static CTOR: extern "C" fn() = {
    extern "C" fn ctor() {
        if !std::env::current_exe().is_ok_and(|path| {
            path.file_name().is_some_and(|name| name == "Discord")
                && path.parent().is_some_and(|dir| dir.ends_with("Contents/MacOS"))
        }) {
            return;
        }
        // Phoenix re-execs itself with its malloc settings unless this is set.
        if std::env::var_os("DISCORD_DESKTOP_MALLOC_REEXEC").is_none() {
            log("macOS: skipping the image before Phoenix's malloc re-exec");
            return;
        }
        std::env::remove_var("DYLD_INSERT_LIBRARIES");
        log("macOS: attaching to the re-exec'd Phoenix image");
        on_attach();
    }
    ctor
};

pub(crate) fn home() -> PathBuf {
    if let Some(dir) = std::env::var_os("EQUICORD_HOME") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        base.join("Equicord")
    }
    #[cfg(unix)]
    {
        if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(data).join("equicord");
        }
        let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
        home.join(".local/share/equicord")
    }
}

pub(crate) fn log(message: &str) {
    let dir = home();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("equicord.log"))
    {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let line = format!("[loader] {message} (pid {}, unix_ms {timestamp})\n", std::process::id());
        let _ = file.write_all(line.as_bytes());
    }
}
