// Rust functions TS plugins can call through equicord.native.

use std::collections::BTreeMap;
use std::sync::{LazyLock, OnceLock, RwLock};

use serde_json::Value;

type Native = fn(&Value) -> Result<Value, String>;

static NATIVES: RwLock<BTreeMap<&'static str, Native>> = RwLock::new(BTreeMap::new());
pub(crate) static PHOENIX_BUILD: OnceLock<String> = OnceLock::new();
static PHOENIX_PACKAGE: LazyLock<Value> = LazyLock::new(|| {
    let Ok(exe) = std::env::current_exe() else {
        return Value::Null;
    };
    let channel = exe.ancestors().skip(1).take(4).find_map(|dir| {
        let bytes = std::fs::read(dir.join("discord-packaging.json")).ok()?;
        let info: Value = serde_json::from_slice(&bytes).ok()?;
        info["channel"].as_str().map(str::to_owned)
    });
    #[cfg(windows)]
    let version = product_version(&exe);
    #[cfg(target_os = "macos")]
    let version = bundle_version(&exe);
    #[cfg(not(any(windows, target_os = "macos")))]
    let version = None::<String>;
    serde_json::json!({ "channel": channel, "version": version })
});

#[cfg(any(test, target_os = "macos"))]
fn bundle_version(exe: &std::path::Path) -> Option<String> {
    let plist = std::fs::read_to_string(exe.parent()?.parent()?.join("Info.plist")).ok()?;
    let (_, value) = plist.split_once("<key>CFBundleShortVersionString</key>")?;
    let (version, _) = value.trim_start().strip_prefix("<string>")?.split_once("</string>")?;
    (version.split('.').count() >= 3 && version.split('.').all(|part| part.parse::<u32>().is_ok()))
        .then(|| version.to_owned())
}

#[cfg(windows)]
fn product_version(exe: &std::path::Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;

    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let size = crate::proxy::GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
    if size == 0 {
        return None;
    }
    let mut data = vec![0u16; (size as usize).div_ceil(2)];
    if crate::proxy::GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
        return None;
    }
    let key: Vec<u16> = r"\StringFileInfo\040904b0\ProductVersion"
        .encode_utf16()
        .chain([0])
        .collect();
    let mut ptr = std::ptr::null_mut();
    let mut length = 0;
    if crate::proxy::VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut ptr, &mut length) == 0 {
        return None;
    }
    let offset = ptr.addr().checked_sub(data.as_ptr().addr())? / 2;
    let text = data.get(offset..offset + length as usize)?;
    String::from_utf16(text.strip_suffix(&[0]).unwrap_or(text)).ok()
}

fn clean_cmd(program: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    cmd.env_remove("DYLD_INSERT_LIBRARIES").env_remove("LD_PRELOAD");
    cmd
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn register(name: &'static str, native: Native) {
    if let Ok(mut natives) = NATIVES.write() {
        natives.insert(name, native);
    }
}

pub fn names() -> Vec<&'static str> {
    NATIVES
        .read()
        .map(|natives| natives.keys().copied().collect())
        .unwrap_or_default()
}

pub fn call(name: &str, args: &Value) -> Result<Value, String> {
    let native = NATIVES.read().ok().and_then(|natives| natives.get(name).copied());
    native.ok_or_else(|| format!("{name} is not available"))?(args)
}

fn speak(args: &Value) -> Result<Value, String> {
    let raw = args[0].as_str().ok_or("speak expects a text string")?;
    let text: String = raw.chars().filter(|c| !c.is_control() || *c == ' ').take(400).collect();
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    let rate = args[1].as_f64().unwrap_or(1.0).clamp(0.25, 4.0);
    let volume = args[2].as_f64().unwrap_or(1.0).clamp(0.0, 1.0);
    if volume <= 0.0 {
        return Ok(Value::Null);
    }
    let voice = args[3]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let _ = volume;
            let wpm = (rate * 180.0).round().clamp(60.0, 500.0) as u32;
            let mut cmd = clean_cmd("/usr/bin/say");
            cmd.arg("-r").arg(wpm.to_string());
            if let Some(v) = voice {
                cmd.arg("-v").arg(v);
            }
            let _ = cmd
                .arg("--")
                .arg(&text)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (rate, voice);
            let spd_vol = (volume * 200.0 - 100.0).round().clamp(-100.0, 100.0) as i32;
            let _ = clean_cmd("spd-say")
                .arg(format!("--volume={spd_vol}"))
                .arg("--")
                .arg(&text)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(windows)]
        {
            let sapi_rate = ((rate - 1.0) * 5.0).round().clamp(-10.0, 10.0) as i32;
            let sapi_vol = (volume * 100.0).round().clamp(0.0, 100.0) as u32;
            let _ = clean_cmd("powershell.exe")
                .args([
                    "-NoProfile",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = [int]$env:EQ_TTS_RATE; $s.Volume = [int]$env:EQ_TTS_VOL; if ($env:EQ_TTS_VOICE) { try { $s.SelectVoice($env:EQ_TTS_VOICE) } catch {} }; $s.Speak($env:EQ_TTS_TEXT)",
                ])
                .env("EQ_TTS_TEXT", &text)
                .env("EQ_TTS_RATE", sapi_rate.to_string())
                .env("EQ_TTS_VOL", sapi_vol.to_string())
                .env("EQ_TTS_VOICE", voice.unwrap_or_default())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    });
    Ok(Value::Null)
}

fn is_magnet_link(url: &str) -> bool {
    let Some((scheme, query)) = url.split_once(":?") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("magnet") || url.contains(['"', '<', '>', '\\']) {
        return false;
    }
    query.split('&').any(|param| {
        let param = param.to_ascii_lowercase();
        if let Some(hash) = param.strip_prefix("xt=urn:btih:") {
            return (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                || (hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_lowercase() || matches!(b, b'2'..=b'7')));
        }
        param
            .strip_prefix("xt=urn:btmh:1220")
            .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

fn open_external(args: &Value) -> Result<Value, String> {
    let url = args[0]
        .as_str()
        .ok_or("openExternal expects a URL string")?
        .trim()
        .to_owned();
    if url.is_empty() || url.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace()) {
        return Err("openExternal URL contains invalid characters".to_owned());
    }
    let valid_scheme = if is_magnet_link(&url) {
        true
    } else if let Some((scheme, rest)) = url.split_once("://") {
        !scheme.is_empty()
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && !rest.is_empty()
            && matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http"
                    | "https"
                    | "discord"
                    | "steam"
                    | "tidal"
                    | "mpv-handler"
                    | "spotify"
                    | "mailto"
                    | "com.epicgames.launcher"
                    | "itunes"
                    | "vrcx"
                    | "tg"
            )
    } else if let Some((scheme, rest)) = url.split_once(':') {
        !scheme.is_empty()
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && !rest.is_empty()
            && scheme.eq_ignore_ascii_case("mailto")
    } else {
        false
    };
    if !valid_scheme {
        return Err("openExternal requires a URL with an allowed scheme".to_owned());
    }
    let url = crate::patches::open_in_app::rewrite(&url).unwrap_or(url);
    // Keep discord:// deep links inside the running Phoenix .app bundle instead of
    // letting LaunchServices route them to Discord Stable. GPUI's open_url cannot pick the app.
    #[cfg(target_os = "macos")]
    if url.to_ascii_lowercase().starts_with("discord://")
        && let Ok(exe) = std::env::current_exe()
        && let Some(app_bundle) = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .filter(|p| p.extension().is_some_and(|e| e == "app"))
            .map(std::path::Path::to_path_buf)
    {
        std::thread::spawn(move || {
            let _ = clean_cmd("/usr/bin/open")
                .arg("-a")
                .arg(app_bundle)
                .arg(&url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
        return Ok(Value::Null);
    }
    // SAFETY: app tasks run on the main thread with the live App.
    crate::plugin_api::notifications::run_on_app(move |app| unsafe {
        crate::components::gpui::platform::open_url(app, &url);
    });
    crate::plugin_api::notifications::wake();
    Ok(Value::Null)
}

fn copy_to_clipboard(args: &Value) -> Result<Value, String> {
    let text = args[0].as_str().ok_or("copyToClipboard expects a string")?.to_owned();
    // SAFETY: app tasks run on the main thread with the live App.
    let queued = crate::components::gpui::platform::ready()
        && crate::plugin_api::notifications::run_on_app(move |app| unsafe {
            crate::components::gpui::platform::write_to_clipboard(app, &text);
        });
    crate::plugin_api::notifications::wake();
    Ok(Value::Bool(queued))
}

fn read_clipboard(_args: &Value) -> Result<Value, String> {
    use crate::components::gpui::{Gpui, click_app};

    // The main thread cannot wait for its own app task.
    if crate::components::settings::on_ui_thread() {
        // SAFETY: on the main thread, click_app is the live App of the running click or 0.
        let text = unsafe { Gpui::app_clipboard_text(click_app() as usize) };
        return Ok(Value::String(text.unwrap_or_default()));
    }
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let queued = crate::plugin_api::notifications::run_on_app(move |app| {
        // SAFETY: app tasks run on the main thread with the live App.
        let _ = send.send(unsafe { Gpui::app_clipboard_text(app as usize) });
    });
    crate::plugin_api::notifications::wake();
    let text = queued
        .then(|| {
            receive
                .recv_timeout(std::time::Duration::from_millis(500))
                .ok()
                .flatten()
        })
        .flatten();
    Ok(Value::String(text.unwrap_or_default()))
}

pub(crate) fn list_plugin_settings(_args: &Value) -> Result<Value, String> {
    let catalog = crate::plugins::all()
        .into_iter()
        .map(|plugin| {
            let settings: Vec<_> = plugin
                .settings
                .iter()
                .filter_map(|setting| setting.key.rsplit_once('.').map(|(_, key)| key))
                .collect();
            (plugin.name.to_owned(), serde_json::json!(settings))
        })
        .collect();
    Ok(Value::Object(catalog))
}

pub(crate) fn get_debug_info(_args: &Value) -> Result<Value, String> {
    let all = crate::plugins::all();
    let enabled: Vec<&str> = all.iter().filter(|p| p.enabled()).map(|p| p.name).collect();
    let userplugins: Vec<&str> = all.iter().filter(|p| p.userplugin).map(|p| p.name).collect();
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "unknown".to_owned());
    let version = env!("CARGO_PKG_VERSION");
    let git_hash = option_env!("EQUICORD_GIT_HASH").unwrap_or("unknown");
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let extension_counts = crate::plugin_api::extensions::counts();
    let badge_count = crate::plugin_api::badges::list_plugin_badges()
        .as_array()
        .map_or(0, Vec::len);
    let notice_count = crate::plugin_api::notices::list().as_array().map_or(0, Vec::len);
    let style_count = crate::api::styles::list_styles().as_array().map_or(0, Vec::len);
    let command_count = crate::plugin_api::commands::list().as_array().map_or(0, Vec::len);
    let summary = format!(
        "**Deadbolt {version}** (`{git_hash}`) on `{os}/{arch}` ({exe})\n\
         Plugins: {}/{} enabled ({} userplugin(s))\n\
         Active registrations: {} command(s), {} badge(s), {} style(s), {} notice(s)",
        enabled.len(),
        all.len(),
        userplugins.len(),
        command_count,
        badge_count,
        style_count,
        notice_count,
    );
    Ok(serde_json::json!({
        "equicordVersion": version,
        "buildTimestamp": env!("EQUICORD_BUILD_TIMESTAMP").parse::<u64>().ok(),
        "debugBuild": cfg!(debug_assertions),
        "buildChannel": PHOENIX_PACKAGE["channel"],
        "clientVersion": PHOENIX_PACKAGE["version"],
        "buildId": PHOENIX_BUILD.get(),
        "gitHash": git_hash,
        "os": os,
        "arch": arch,
        "exe": exe,
        "totalPlugins": all.len(),
        "enabledCount": enabled.len(),
        "enabledPlugins": enabled,
        "userplugins": userplugins,
        "extensionCounts": extension_counts,
        "badgeCount": badge_count,
        "noticeCount": notice_count,
        "styleCount": style_count,
        "commandCount": command_count,
        "summary": summary,
    }))
}

fn spawn_mpv(args: &Value) -> Result<Value, String> {
    let url = args[0]
        .as_str()
        .ok_or("spawnMpv expects a URL string")?
        .trim()
        .to_owned();
    if !url.starts_with("https://") {
        return Err("spawnMpv only allows https:// URLs".to_owned());
    }
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &["/opt/homebrew/bin/mpv", "/usr/local/bin/mpv", "mpv"]
    } else {
        &["mpv"]
    };
    for bin in candidates {
        if bin.starts_with('/') && !std::path::Path::new(bin).exists() {
            continue;
        }
        if let Ok(mut child) = clean_cmd(bin)
            .arg("--")
            .arg(&url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

pub(super) fn sanitize_download_filename(raw: &str) -> String {
    let base = raw.split(['/', '\\']).next_back().unwrap_or(raw);
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(180)
        .collect();
    let trimmed = clean.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "download".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn download_to_downloads(args: &Value) -> Result<Value, String> {
    let url = args[0]
        .as_str()
        .ok_or("downloadToDownloads expects a URL string")?
        .trim()
        .to_owned();
    if !url.starts_with("https://") {
        return Err("downloadToDownloads only allows https:// URLs".to_owned());
    }
    let hint = args[1]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(sanitize_download_filename)
        .unwrap_or_else(|| {
            let path_part = url.split(['?', '#']).next().unwrap_or(&url);
            sanitize_download_filename(path_part.rsplit('/').next().unwrap_or("download"))
        });
    let downloads_dir = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(std::path::PathBuf::from))
        .ok_or("Could not resolve home directory")?
        .join("Downloads");
    std::thread::spawn(move || {
        let Some(bytes) = crate::api::rest::download_https(&url) else {
            return;
        };
        if bytes.is_empty() || std::fs::create_dir_all(&downloads_dir).is_err() {
            return;
        }
        let mut dest = downloads_dir.join(&hint);
        if dest.exists() {
            let stem = dest
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("download")
                .to_owned();
            let ext = dest.extension().and_then(|e| e.to_str()).map(str::to_owned);
            for i in 1..=999 {
                let candidate = match &ext {
                    Some(e) => format!("{stem} ({i}).{e}"),
                    None => format!("{stem} ({i})"),
                };
                let p = downloads_dir.join(candidate);
                if !p.exists() {
                    dest = p;
                    break;
                }
            }
        }
        let _ = std::fs::write(&dest, bytes);
    });
    Ok(Value::Bool(true))
}

#[cfg(windows)]
fn list_toolbox_actions() -> Value {
    let mut actions = Vec::new();
    for plugin in super::all().into_iter().filter(|plugin| plugin.enabled()) {
        let rows = crate::bridge::toolbox_rows(plugin);
        for label in plugin
            .toolbox_actions
            .iter()
            .map(|action| action.label)
            .chain(rows.iter().map(|row| row.0))
        {
            actions.push(serde_json::json!([plugin.name, label]));
        }
    }
    Value::Array(actions)
}

#[cfg(windows)]
fn run_toolbox_action(args: &Value) -> Result<Value, String> {
    let (name, label) = (args[0].as_str(), args[1].as_str());
    let plugin = super::all()
        .into_iter()
        .find(|plugin| Some(plugin.name) == name && plugin.enabled())
        .ok_or("That plugin is not enabled")?;
    if let Some(action) = plugin.toolbox_actions.iter().find(|action| Some(action.label) == label) {
        (action.run)();
    } else if let Some(row) = crate::bridge::toolbox_rows(plugin)
        .iter()
        .find(|row| Some(row.0) == label)
    {
        crate::bridge::toolbox_click(plugin, row.0);
    }
    Ok(Value::Null)
}

fn show_item_in_folder(args: &Value) -> Result<Value, String> {
    let raw = args[0].as_str().ok_or("showItemInFolder expects a path string")?.trim();
    let path = std::path::PathBuf::from(raw);
    if !path.is_absolute() || !path.exists() {
        return Ok(Value::Bool(false));
    }
    let Ok(path) = std::fs::canonicalize(&path) else {
        return Ok(Value::Bool(false));
    };
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(std::path::PathBuf::from))
        .and_then(|h| std::fs::canonicalize(h).ok());
    let equicord_home = std::fs::canonicalize(crate::home()).ok();
    let allowed = home.as_ref().is_some_and(|h| path.starts_with(h))
        || equicord_home.as_ref().is_some_and(|h| path.starts_with(h));
    if !allowed {
        return Err("showItemInFolder only allows paths inside your home directory".to_owned());
    }
    Ok(Value::Bool(reveal_saved_file(path)))
}

pub(crate) fn reveal_saved_file(path: std::path::PathBuf) -> bool {
    // SAFETY: app tasks run on the main thread with the live App.
    let queued = crate::components::gpui::platform::ready()
        && crate::plugin_api::notifications::run_on_app(move |app| unsafe {
            crate::components::gpui::platform::reveal_path(app, &path);
        });
    crate::plugin_api::notifications::wake();
    queued
}

#[cfg(target_os = "macos")]
pub(crate) fn resolve_time_zone(args: &Value) -> Result<Value, String> {
    use core::ffi::c_void;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const CF_EPOCH_OFFSET_SECS: f64 = 978_307_200.0; // 2001-01-01T00:00:00Z - 1970-01-01T00:00:00Z

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external: u8,
        ) -> *const c_void;
        fn CFStringGetCString(s: *const c_void, buf: *mut u8, buf_size: isize, encoding: u32) -> u8;
        fn CFTimeZoneCreateWithName(alloc: *const c_void, name: *const c_void, try_abbrev: u8) -> *const c_void;
        fn CFTimeZoneCopyDefault() -> *const c_void;
        fn CFTimeZoneGetName(tz: *const c_void) -> *const c_void;
        fn CFTimeZoneGetSecondsFromGMT(tz: *const c_void, at: f64) -> f64;
        fn CFTimeZoneCopyAbbreviation(tz: *const c_void, at: f64) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    unsafe fn cf_to_string(cf_str: *const c_void) -> Option<String> {
        if cf_str.is_null() {
            return None;
        }
        let mut buf = [0u8; 128];
        if CFStringGetCString(cf_str, buf.as_mut_ptr(), buf.len() as isize, K_CF_STRING_ENCODING_UTF8) != 0 {
            let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            std::str::from_utf8(&buf[..len]).ok().map(str::to_owned)
        } else {
            None
        }
    }

    let zone_arg = args[0].as_str().map(str::trim).filter(|s| !s.is_empty());
    let epoch_ms = args[1].as_f64().unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
    });
    let cf_at = (epoch_ms / 1000.0) - CF_EPOCH_OFFSET_SECS;

    // SAFETY: CoreFoundation functions validate null arguments and return owned CF objects released below.
    unsafe {
        let tz = if let Some(name) = zone_arg {
            let cf_name = CFStringCreateWithBytes(
                core::ptr::null(),
                name.as_ptr(),
                name.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                0,
            );
            if cf_name.is_null() {
                return Ok(serde_json::json!({ "valid": false }));
            }
            let tz = CFTimeZoneCreateWithName(core::ptr::null(), cf_name, 1);
            CFRelease(cf_name);
            tz
        } else {
            CFTimeZoneCopyDefault()
        };
        if tz.is_null() {
            return Ok(serde_json::json!({ "valid": false }));
        }
        let offset_secs = CFTimeZoneGetSecondsFromGMT(tz, cf_at);
        let canonical = cf_to_string(CFTimeZoneGetName(tz)).unwrap_or_else(|| "UTC".to_owned());
        let cf_abbr = CFTimeZoneCopyAbbreviation(tz, cf_at);
        let abbr = cf_to_string(cf_abbr).unwrap_or_default();
        if !cf_abbr.is_null() {
            CFRelease(cf_abbr);
        }
        CFRelease(tz);
        Ok(serde_json::json!({
            "valid": true,
            "timeZone": canonical,
            "offsetSeconds": offset_secs.round() as i64,
            "abbreviation": abbr,
        }))
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn resolve_time_zone(args: &Value) -> Result<Value, String> {
    use jiff::{Timestamp, tz::TimeZone};

    let name = args[0].as_str().unwrap_or_default().trim();
    let zone = if name.is_empty() {
        TimeZone::try_system()
    } else {
        TimeZone::get(name)
    };
    let Ok(zone) = zone else {
        return Ok(serde_json::json!({ "valid": false }));
    };
    let at = match args[1].as_i64() {
        Some(ms) => Timestamp::from_millisecond(ms).map_err(|error| error.to_string())?,
        None => Timestamp::now(),
    };
    let info = zone.to_offset_info(at);
    Ok(serde_json::json!({
        "valid": true,
        "timeZone": zone.iana_name().unwrap_or(name),
        "offsetSeconds": info.offset().seconds(),
        "abbreviation": info.abbreviation(),
    }))
}

#[cfg(any(windows, target_os = "macos"))]
fn toggle_devtools(_args: &Value) -> Result<Value, String> {
    Ok(Value::Bool(crate::plugins::devtools::toggle()))
}

fn relaunch(_args: &Value) -> Result<Value, String> {
    #[cfg(windows)]
    {
        use crate::plugin_api::notifications::{self, AppRefusal};

        notifications::on_app(|_| crate::patches::relaunch::request()).map_err(|refusal| match refusal {
            AppRefusal::NotHooked => "relaunch: the main thread hook is not installed".to_owned(),
            AppRefusal::Full => "relaunch: too many tasks are waiting for the main thread".to_owned(),
        })?;
        notifications::wake();
    }
    #[cfg(not(windows))]
    crate::patches::relaunch::request();
    Ok(Value::Null)
}

fn get_spotify_state(_args: &Value) -> Result<Value, String> {
    Ok(crate::plugin_api::user_area::spotify_state_json())
}

fn set_dev_banner(args: &Value) -> Result<Value, String> {
    crate::plugin_api::user_area::set_dev_banner(&args[0]);
    Ok(Value::Bool(true))
}

fn set_typing_tweaks(args: &Value) -> Result<Value, String> {
    crate::plugin_api::typing_tweaks::set_state(&args[0]);
    Ok(Value::Bool(true))
}

fn set_music_lyrics(args: &Value) -> Result<Value, String> {
    crate::plugin_api::user_area::set_music_lyrics(&args[0]);
    Ok(Value::Bool(true))
}

fn set_external_music_state(args: &Value) -> Result<Value, String> {
    crate::plugin_api::user_area::set_external_music_state(&args[0]);
    Ok(Value::Bool(true))
}

fn random_bytes(args: &Value) -> Result<Value, String> {
    let len = args[0]
        .as_u64()
        .filter(|len| (1..=1024).contains(len))
        .ok_or("length must be 1 to 1024")?;
    let mut bytes = vec![0; len as usize];
    getrandom::fill(&mut bytes).map_err(|err| err.to_string())?;
    Ok(serde_json::json!(bytes))
}

pub(crate) fn random_hex(args: &Value) -> Result<Value, String> {
    use std::fmt::Write;

    let length = args[0]
        .as_u64()
        .filter(|n| (1..=256).contains(n))
        .ok_or("Expected 1 to 256 bytes")?;
    let mut bytes = vec![0; length as usize];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").unwrap();
    }
    Ok(Value::String(hex))
}

pub(crate) fn list_time_zones(_: &Value) -> Result<Value, String> {
    let names = jiff::tz::db().available().map(|name| Value::String(name.to_string()));
    Ok(Value::Array(names.collect()))
}

pub fn register_os() {
    #[cfg(windows)]
    register("vscodeWindowTitle", |_| {
        Ok(super::vscode_title::title().map_or(Value::Null, Value::String))
    });
    #[cfg(windows)]
    register("listToolboxActions", |_| Ok(list_toolbox_actions()));
    #[cfg(windows)]
    register("runToolboxAction", run_toolbox_action);
    register("randomBytes", random_bytes);
    register("randomHex", random_hex);
    register("speak", speak);
    #[cfg(windows)]
    register("requestSpeechVoices", |_| {
        use std::os::windows::process::CommandExt;
        std::thread::spawn(|| {
            let voices = clean_cmd("powershell.exe")
                .creation_flags(0x08000000)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Speech
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
try {
    $voices = @(foreach ($voice in $s.GetInstalledVoices()) {
        if ($voice.Enabled) {
            @{ name = $voice.VoiceInfo.Name; language = $voice.VoiceInfo.Culture.Name }
        }
    })
    ConvertTo-Json -InputObject $voices -Compress
} finally {
    $s.Dispose()
}
"#,
                ])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| serde_json::from_slice::<Value>(&output.stdout).ok());
            crate::bridge::dispatch_event("equicord:speech-voices", serde_json::json!({ "voices": voices }));
        });
        Ok(Value::Null)
    });
    register("openExternal", open_external);
    register("spawnMpv", spawn_mpv);
    register("downloadToDownloads", download_to_downloads);
    register("downloadAttachments", super::download_all_attachments::download);
    super::download_manager::register();
    register("showItemInFolder", show_item_in_folder);
    register("copyToClipboard", copy_to_clipboard);
    register("readClipboard", read_clipboard);
    register("getDebugInfo", get_debug_info);
    register("relaunch", relaunch);
    register("listPluginSettings", list_plugin_settings);
    register("clientImportSources", super::client_import::sources);
    register("clientImportRun", super::client_import::run);
    register("userPluginList", super::user_plugins::list);
    register("userPluginSource", super::user_plugins::source);
    register("userPluginInstall", super::user_plugins::install);
    register("userPluginRemove", super::user_plugins::remove);
    register("openSettingsFolder", |_| {
        crate::components::settings::tabs::equicord::open_settings_folder();
        Ok(Value::Null)
    });
    register("checkForUpdates", |_| {
        crate::components::settings::tabs::updater::check();
        Ok(Value::Null)
    });
    register("openEquicordSettings", |args| {
        let title = args[0].as_str().ok_or("Expected a settings page")?;
        if title == "QuickCSS" {
            crate::components::settings::tabs::themes::open_quick_css_editor("");
            return Ok(Value::Bool(true));
        }
        Ok(Value::Bool(crate::components::settings::open_page(title)))
    });
    register("resolveTimeZone", resolve_time_zone);
    register("listTimeZones", list_time_zones);
    register("getSpotifyState", get_spotify_state);
    register("setContentWarnings", crate::plugin_api::content_warning::set);
    register("setScreenCover", crate::plugin_api::screen_cover::set);
    register("appLockStatus", crate::plugin_api::screen_cover::lock_status);
    register("appLockCheck", crate::plugin_api::screen_cover::check_password);
    register("appLockSet", crate::plugin_api::screen_cover::set_password);
    register("storageInspect", super::local_files::inspect);
    register("storageClear", super::local_files::clear);
    register("rollbackStatus", super::local_files::status);
    register("rollbackSave", super::local_files::save);
    register("rollbackRestore", super::local_files::restore);
    register("privateNotificationsReady", |_| {
        Ok(Value::Bool(crate::plugin_api::notifications::desktop::private_ready()))
    });
    register("setUserAvatars", crate::plugin_api::user_avatars::set);
    register("setLocalActivity", crate::plugin_api::local_activity::set);
    register("lastPresence", crate::plugin_api::local_activity::last);
    register("setDevBanner", set_dev_banner);
    register("setEmojiImages", crate::components::emoji_images::set);
    register("setTypingTweaks", set_typing_tweaks);
    register("setMusicLyrics", set_music_lyrics);
    register("setExternalMusicState", set_external_music_state);
    #[cfg(any(windows, target_os = "macos"))]
    register("toggleDevTools", toggle_devtools);
}

#[cfg(test)]
mod tests {
    use super::resolve_time_zone;
    use serde_json::json;

    #[test]
    fn magnet_links_need_an_exact_topic_and_can_include_tracker_urls() {
        assert!(super::is_magnet_link(
            "magnet:?dn=Ubuntu+ISO&xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa&tr=udp://example.org"
        ));
        for url in [
            "magnet://example.org",
            "magnet:?dn=x",
            "magnet:?xt=urn:btih:",
            "magnet:?xt=urn:x:1\"-a",
            "magnet:?xt=urn:x:1\n",
        ] {
            assert!(!super::is_magnet_link(url));
        }
    }

    #[test]
    fn reads_phoenix_bundle_version() {
        let Some(path) = std::env::var_os("EQUICORD_TEST_MACHO") else {
            return;
        };
        let path = std::path::Path::new(&path);
        if path
            .parent()
            .and_then(|dir| dir.file_name())
            .is_some_and(|dir| dir == "MacOS")
        {
            assert!(super::bundle_version(path).is_some());
        }
    }

    #[cfg(windows)]
    #[test]
    fn reads_phoenix_product_version() {
        let Some(path) = std::env::var_os("EQUICORD_TEST_PE") else {
            return;
        };
        let version = super::product_version(std::path::Path::new(&path)).unwrap();
        assert!(version.split('.').count() >= 3 && version.split('.').all(|part| part.parse::<u32>().is_ok()));
    }

    #[test]
    fn magnet_links_require_a_valid_info_hash() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        assert!(super::is_magnet_link(&format!(
            "magnet:?xt=urn:btih:{hash}&tr=udp://example.org"
        )));
        assert!(super::is_magnet_link(&format!(
            "magnet:?xt=urn:btmh:1220{}",
            "ab".repeat(32)
        )));
        assert!(!super::is_magnet_link("magnet:?xt=urn:btih:short"));
        assert!(!super::is_magnet_link(&format!("file:?xt=urn:btih:{hash}")));
        assert!(!super::is_magnet_link(&format!("magnet:?xt=urn:btih:{hash}&dn=<bad>")));
    }

    #[test]
    fn timezone_offset_follows_the_requested_date() {
        let winter = resolve_time_zone(&json!(["America/New_York", 1704067200000_i64])).unwrap();
        let summer = resolve_time_zone(&json!(["America/New_York", 1719792000000_i64])).unwrap();
        assert_eq!(winter["offsetSeconds"], -18000);
        assert_eq!(summer["offsetSeconds"], -14400);
    }

    #[test]
    fn unknown_timezone_is_invalid() {
        let zone = resolve_time_zone(&json!(["Equicord/Nowhere"])).unwrap();
        assert_eq!(zone["valid"], false);
    }
}
