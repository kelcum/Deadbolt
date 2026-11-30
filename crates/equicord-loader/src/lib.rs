#[cfg(windows)]
mod artwork;
mod gate;
#[cfg(all(windows, target_arch = "x86_64"))]
mod build_expiry;
#[cfg(windows)]
mod gpui;
mod hook;
mod image;
#[cfg(windows)]
mod krisp;
#[cfg(windows)]
mod main_settings;
#[cfg(windows)]
mod plugins;
#[cfg(windows)]
mod proxy;
#[cfg(windows)]
mod relaunch;
#[cfg(windows)]
mod recognition;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod settings_model;
#[cfg(windows)]
mod startup_timings;
mod sys;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::image::Image;

static GATE_STATUS: Mutex<Option<String>> = Mutex::new(None);
#[cfg(windows)]
static DEVTOOLS_STATUS: Mutex<Option<String>> = Mutex::new(None);
#[cfg(windows)]
static SETTINGS_STATUS: Mutex<Option<Result<usize, String>>> = Mutex::new(None);

fn on_attach() {
    let host = Image::host();
    let status =
        host.as_ref().map_or_else(|| "gate: host image not found".to_owned(), gate::open);
    if let Ok(mut slot) = GATE_STATUS.lock() {
        *slot = Some(status);
    }
    #[cfg(windows)]
    {
        let status = host
            .as_ref()
            .map_or_else(|| "devtools: host image not found".to_owned(), plugins::devtools::enable);
        if let Ok(mut slot) = DEVTOOLS_STATUS.lock() {
            *slot = Some(status);
        }
    }
    #[cfg(windows)]
    if let Some(host) = &host {
        // Install the sidebar before Phoenix can open settings.
        if let Ok(mut status) = SETTINGS_STATUS.lock() {
            *status = Some(settings::install(host));
        }
    }
    std::thread::spawn(start);
}

#[cfg(windows)]
#[no_mangle]
pub extern "system" fn DllMain(
    _module: *mut std::ffi::c_void,
    reason: u32,
    _reserved: *mut std::ffi::c_void,
) -> i32 {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        on_attach();
    }
    1
}

#[cfg(all(unix, not(target_os = "macos")))]
#[used]
#[link_section = ".init_array"]
static CTOR: extern "C" fn() = {
    extern "C" fn ctor() {
        on_attach();
    }
    ctor
};

#[cfg(target_os = "macos")]
#[used]
#[link_section = "__DATA,__mod_init_func"]
static CTOR: extern "C" fn() = {
    extern "C" fn ctor() {
        on_attach();
    }
    ctor
};

fn start() {

    log(&format!(
        "loaded into {}",
        std::env::current_exe().map_or_else(|_| "the host".into(), |p| p.display().to_string())
    ));
    if let Some(status) = GATE_STATUS.lock().ok().and_then(|mut s| s.take()) {
        log(&status);
    }
    #[cfg(windows)]
    if let Some(status) = DEVTOOLS_STATUS.lock().ok().and_then(|mut s| s.take()) {
        log(&status);
    }
    #[cfg(windows)]
    let developer_mode = match SETTINGS_STATUS.lock().ok().and_then(|mut status| status.take()) {
        Some(Ok(developer_mode)) => {
            log("settings: Equicord section installed");
            Some(developer_mode)
        }
        Some(Err(err)) => {
            log(&format!("settings: {err}"));
            None
        }
        None => None,
    };
    log(&hook::self_test());
    #[cfg(all(windows, target_arch = "x86_64"))]
    if settings_model::get("patchBuildExpiry") {
        if let Some(host) = Image::host() {
            log(&build_expiry::disable(&host));
        }
    }
    #[cfg(windows)]
    log(&krisp::install());
    #[cfg(windows)]
    log(&plugins::notrack::install());
    #[cfg(windows)]
    relaunch::install();
    #[cfg(windows)]
    if let (Some(host), Some(developer_mode)) = (Image::host(), developer_mode) {
        recognition::start();
        if let Err(err) = gpui::prepare(&host, developer_mode) {
            log(&format!("settings: GPUI controls unavailable: {err}"));
        }
    }
}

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
    if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open(dir.join("equicord.log"))
    {
        let _ = writeln!(file, "[loader] {message} (pid {})", std::process::id());
    }
}
