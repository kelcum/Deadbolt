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

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::utils::image::Image;

const SAVED_ANSWERS_MAX: u64 = 4 << 20;
const STALE_ANSWERS: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);
const SAVE_ANSWERS_AFTER: [std::time::Duration; 3] = [
    std::time::Duration::ZERO,
    std::time::Duration::from_secs(60),
    std::time::Duration::from_secs(600),
];

fn restore_answers(host: &Image) -> Option<(PathBuf, String)> {
    let path = home()
        .join("cache")
        .join(format!("locate-{}.bin", host.build()?.cache_name()));
    let saved = std::fs::File::open(&path).and_then(|file| {
        let mut saved = Vec::new();
        file.take(SAVED_ANSWERS_MAX + 1).read_to_end(&mut saved)?;
        Ok((saved.len() as u64 <= SAVED_ANSWERS_MAX).then_some(saved))
    });
    let status = match saved {
        Ok(Some(saved)) => match host.restore(&saved) {
            Ok(count) => format!("locate cache: {count} answers restored"),
            Err(_) => "locate cache: saved answers are malformed, ignored".to_owned(),
        },
        Ok(None) => "locate cache: saved answers are too large, ignored".to_owned(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            "locate cache: nothing saved for this build yet".to_owned()
        }
        Err(err) => format!("locate cache: could not read {}: {err}", path.display()),
    };
    Some((path, status))
}

fn save_answers(host: &Image, path: &Path) -> Option<String> {
    let saved = host.snapshot()?;
    let dir = path.parent()?;
    let staged = path.with_extension(format!("{}.new", std::process::id()));
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&staged, &saved))
        .and_then(|()| std::fs::rename(&staged, path));
    if let Err(err) = written {
        let _ = std::fs::remove_file(&staged);
        host.unsaved();
        return Some(format!("locate cache: could not save {}: {err}", path.display()));
    }
    for other in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = other.file_name();
        let name = name.to_string_lossy();
        let stale = other
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > STALE_ANSWERS);
        if stale && name.starts_with("locate-") && name.ends_with(".bin") && other.path() != path {
            let _ = std::fs::remove_file(other.path());
        }
    }
    Some(format!("locate cache: saved {} bytes for the next launch", saved.len()))
}

fn on_host(host: Option<&Image>, name: &str, install: impl FnOnce(&Image) -> String) -> String {
    host.map_or_else(|| format!("{name}: host image not found"), install)
}

fn on_attach() {
    let host = Image::host();
    let answers = host.as_ref().and_then(restore_answers);
    #[cfg(any(windows, target_os = "linux"))]
    plugins::register_native();
    let mut status = vec![on_host(host.as_ref(), "gate", patches::gate::open)];
    status.extend(answers.iter().map(|(_, restored)| restored.clone()));
    #[cfg(any(windows, target_os = "linux"))]
    status.extend(host.as_ref().map(bridge::patch_builtins).unwrap_or_default());
    #[cfg(windows)]
    if plugins::devtools::PLUGIN.enabled() {
        status.push(on_host(host.as_ref(), "devtools", plugins::devtools::enable));
    }
    #[cfg(any(windows, target_os = "linux"))]
    status.push(api::stores::install());
    #[cfg(any(windows, target_os = "linux"))]
    status.push(on_host(host.as_ref(), "gateway", patches::gateway::install));
    #[cfg(any(windows, target_os = "linux"))]
    status.push(on_host(host.as_ref(), "input", patches::input::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "rest", api::rest::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "typing", patches::typing::install));
    #[cfg(any(windows, target_os = "linux"))]
    status.push(on_host(host.as_ref(), "notifications", api::notifications::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "messages", patches::messages::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "context menus", patches::context_menus::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "chat bar", patches::chat_bar::install));
    #[cfg(windows)]
    status.push(on_host(
        host.as_ref(),
        "message popover",
        patches::message_popover::install,
    ));
    #[cfg(windows)]
    status.push(on_host(
        host.as_ref(),
        "message render",
        patches::message_render::install,
    ));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "profiles", patches::profiles::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "member list", patches::member_list::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "header bar", patches::header_bar::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "user area", patches::user_area::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "server list", patches::server_list::install));
    #[cfg(windows)]
    status.push(on_host(host.as_ref(), "channel list", patches::channel_list::install));
    #[cfg(any(windows, target_os = "linux"))]
    status.push(on_host(host.as_ref(), "notrack", plugins::notrack::events::install));
    // Install the sidebar before Phoenix can open settings.
    #[cfg(any(windows, target_os = "linux"))]
    let settings = host.as_ref().map(components::settings::install);
    #[cfg(any(windows, target_os = "linux"))]
    if let (Some(host), Some(Ok(_))) = (&host, &settings) {
        status.push(components::artwork::install(host));
    }
    #[cfg(target_os = "linux")]
    status.push(plugins::notrack::install());
    #[cfg(target_os = "macos")]
    status.push("themes: off, Equicord runs nothing on Phoenix's main thread on macOS yet".to_owned());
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
                Some(Ok(installed)) => {
                    log(&installed.status);
                    api::recognition::start();
                    components::settings::tabs::updater::start();
                }
                Some(Err(err)) => log(&format!("settings: {err}")),
                None => {}
            }
            #[cfg(windows)]
            log(&plugins::notrack::install());
            bridge::start();
        }
        #[cfg(windows)]
        {
            log(&patches::krisp::install());
            log(&on_host(host.as_ref(), "actions", api::actions::install));
            log(&on_host(host.as_ref(), "composer", api::composer::install));
            patches::ctrl_q::install();
        }
        #[cfg(any(windows, target_os = "linux"))]
        if let (Some(host), Some(Ok(installed))) = (&host, settings) {
            if let Err(err) = components::gpui::prepare(host, installed.developer_mode) {
                log(&format!("settings: GPUI controls unavailable: {err}"));
            }
        }
        #[cfg(windows)]
        if let Some(host) = &host {
            api::users::prepare(host);
        }
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(host) = &host {
            log(&patches::themes::start(host));
        }
        if let (Some(host), Some((path, _))) = (&host, &answers) {
            for wait in SAVE_ANSWERS_AFTER {
                std::thread::sleep(wait);
                if let Some(saved) = save_answers(host, path) {
                    log(&saved);
                }
            }
        }
    });
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_owned())
}

fn attach() {
    if let Err(panic) = std::panic::catch_unwind(on_attach) {
        let why = panic_text(panic.as_ref());
        std::thread::spawn(move || {
            log(&format!(
                "attach stopped by a panic, what was hooked before it stays hooked: {why}"
            ));
        });
    }
}

#[cfg(windows)]
#[no_mangle]
pub extern "system" fn DllMain(_module: *mut std::ffi::c_void, reason: u32, _reserved: *mut std::ffi::c_void) -> i32 {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        if first_loader_in_this_process() {
            patches::relaunch::wait_for_previous();
            attach();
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
    let name = utils::sys::wide(format!("Local\\Equicord-loader-{}", std::process::id()));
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
        if !std::env::current_exe().is_ok_and(|path| {
            path.file_name()
                .is_some_and(|name| name == "discord-phoenix" || name == "DiscordDevelopment")
        }) {
            return;
        }
        attach();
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
        attach();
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

#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn phoenix_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("DiscordPhoenix");
    #[cfg(target_os = "linux")]
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?
        .join("discord-phoenix");
    Some(dir)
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

#[cfg(any(windows, target_os = "linux"))]
pub(crate) struct LogOnce(std::sync::OnceLock<()>);

#[cfg(any(windows, target_os = "linux"))]
impl LogOnce {
    pub(crate) const fn new() -> LogOnce {
        LogOnce(std::sync::OnceLock::new())
    }

    pub(crate) fn log(&self, message: impl FnOnce() -> String) {
        if self.0.set(()).is_ok() {
            log(&message());
        }
    }
}

#[cfg(test)]
mod panic_tests {
    #[test]
    fn a_panic_is_named_by_its_message() {
        let literal = std::panic::catch_unwind(|| panic!("no code section")).unwrap_err();
        assert_eq!(super::panic_text(literal.as_ref()), "no code section");
        let formatted = std::panic::catch_unwind(|| panic!("index {} of {}", 7, 3)).unwrap_err();
        assert_eq!(super::panic_text(formatted.as_ref()), "index 7 of 3");
        let other = std::panic::catch_unwind(|| std::panic::panic_any(5u8)).unwrap_err();
        assert_eq!(super::panic_text(other.as_ref()), "no message");
    }
}
