// QuickCSS, local Themes, online Theme links, built-in Theme presets, CSS variable
// parser, and plugin stylesheet registry matching Equicord's @api/Styles & @api/Themes.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::RwLock;

use serde_json::{json, Value};

use crate::api::settings_model;
use crate::home;

const MAX_CSS_BYTES: usize = 2 << 20;
pub const ENABLED_THEMES_KEY: &str = "enabledThemes";
pub const THEME_LINKS_KEY: &str = "themeLinks";

#[derive(Clone, Debug)]
struct PluginStyle {
    owner: String,
    id: String,
    css: String,
    enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeMeta {
    pub file: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub version: String,
    pub source: String,
    pub enabled: bool,
}

#[derive(Clone, Debug)]
struct ThemePreset {
    file: &'static str,
    css: &'static str,
}

const PRESETS: [ThemePreset; 6] = [
    ThemePreset {
        file: "midnight.theme.css",
        css: "/**\n * @name Midnight\n * @author Equicord\n * @version 1.0.0\n * @description Deep obsidian dark theme with soft blurple accents.\n */\n:root {\n  --background-primary: #111218;\n  --background-secondary: #0d0e13;\n  --background-tertiary: #090a0e;\n  --brand-500: #5865f2;\n  --text-normal: #e6e8f0;\n  --text-muted: #9aa0b4;\n}\n",
    },
    ThemePreset {
        file: "catppuccin-mocha.theme.css",
        css: "/**\n * @name Catppuccin Mocha\n * @author Catppuccin\n * @version 1.0.0\n * @description Soothing pastel dark theme with lavender & mauve highlights.\n */\n:root {\n  --background-primary: #1e1e2e;\n  --background-secondary: #181825;\n  --background-tertiary: #11111b;\n  --brand-500: #cba6f7;\n  --text-normal: #cdd6f4;\n  --text-muted: #a6adc8;\n}\n",
    },
    ThemePreset {
        file: "dracula.theme.css",
        css: "/**\n * @name Dracula\n * @author Dracula\n * @version 1.0.0\n * @description Classic dark theme with vivid purple and cyan accents.\n */\n:root {\n  --background-primary: #282a36;\n  --background-secondary: #21222c;\n  --background-tertiary: #191a21;\n  --brand-500: #bd93f9;\n  --text-normal: #f8f8f2;\n  --text-muted: #6272a4;\n}\n",
    },
    ThemePreset {
        file: "nord.theme.css",
        css: "/**\n * @name Nord\n * @author Arctic Ice Studio\n * @version 1.0.0\n * @description Arctic, north-bluish palette with frost cyan accents.\n */\n:root {\n  --background-primary: #2e3440;\n  --background-secondary: #272c36;\n  --background-tertiary: #20242d;\n  --brand-500: #88c0d0;\n  --text-normal: #eceff4;\n  --text-muted: #d8dee9;\n}\n",
    },
    ThemePreset {
        file: "rose-pine.theme.css",
        css: "/**\n * @name Rose Pine\n * @author Rose Pine\n * @version 1.0.0\n * @description All natural pine, faux fur and a bit of soho vibes.\n */\n:root {\n  --background-primary: #191724;\n  --background-secondary: #1f1d2e;\n  --background-tertiary: #14121e;\n  --brand-500: #ebbcba;\n  --text-normal: #e0def4;\n  --text-muted: #908caa;\n}\n",
    },
    ThemePreset {
        file: "amoled-dark.theme.css",
        css: "/**\n * @name AMOLED Dark\n * @author Equicord\n * @version 1.0.0\n * @description True pitch-black backgrounds crafted for OLED displays.\n */\n:root {\n  --background-primary: #000000;\n  --background-secondary: #050507;\n  --background-tertiary: #000000;\n  --brand-500: #5865f2;\n  --text-normal: #f2f3f5;\n  --text-muted: #949ba4;\n}\n",
    },
];

#[derive(Clone, Debug, Default)]
pub struct ThemePalette {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub bg_rgb: Option<[f32; 3]>,
    pub bg_primary_rgb: Option<[f32; 3]>,
    pub bg_secondary_rgb: Option<[f32; 3]>,
    pub bg_tertiary_rgb: Option<[f32; 3]>,
    pub surface_rgb: Option<[f32; 3]>,
    pub border_rgb: Option<[f32; 3]>,
    pub header_rgb: Option<[f32; 3]>,
    pub accent_rgb: Option<[f32; 3]>,
    pub text_rgb: Option<[f32; 3]>,
    pub muted_rgb: Option<[f32; 3]>,
}

static PLUGIN_STYLES: RwLock<Vec<PluginStyle>> = RwLock::new(Vec::new());
static ONLINE_CACHE: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());
static THEME_REV: AtomicU64 = AtomicU64::new(1);
static HOST_LIGHT_MODE: AtomicBool = AtomicBool::new(false);
static ONLINE_SYNC_RUNNING: AtomicBool = AtomicBool::new(false);
static ONLINE_SYNC_PENDING: AtomicBool = AtomicBool::new(false);
static SETTINGS_LISTENER_REGISTERED: AtomicBool = AtomicBool::new(false);
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn on_style_setting_change(key: &str) {
    if key == "useQuickCss" || key == ENABLED_THEMES_KEY || key == THEME_LINKS_KEY {
        bump_theme_revision();
    }
}

fn ensure_settings_listener() {
    if !SETTINGS_LISTENER_REGISTERED.load(Ordering::Acquire)
        && !SETTINGS_LISTENER_REGISTERED.swap(true, Ordering::AcqRel)
    {
        settings_model::on_change(on_style_setting_change);
    }
}

pub fn host_light_mode() -> bool {
    HOST_LIGHT_MODE.load(Ordering::Acquire)
}

pub fn set_host_light_mode(is_light: bool) {
    if HOST_LIGHT_MODE.swap(is_light, Ordering::AcqRel) != is_light {
        bump_theme_revision();
    }
}

pub fn theme_revision() -> u64 {
    ensure_settings_listener();
    THEME_REV.load(Ordering::Acquire)
}

pub fn bump_theme_revision() {
    THEME_REV.fetch_add(1, Ordering::AcqRel);
}

pub fn quick_css_file_path() -> PathBuf {
    home().join("settings").join("quickCss.css")
}

pub fn themes_dir_path() -> PathBuf {
    home().join("themes")
}

fn online_cache_dir() -> PathBuf {
    home().join("cache").join("themes")
}

fn url_cache_file(url: &str) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    online_cache_dir().join(format!("{h:016x}.css"))
}

fn sanitize_theme_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err("invalid theme filename".to_owned());
    }
    let clean = if trimmed.ends_with(".css") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.theme.css")
    };
    Ok(clean)
}

pub fn get_quick_css() -> String {
    fs::read_to_string(quick_css_file_path()).unwrap_or_default()
}

pub fn set_quick_css(css: &str) -> Result<(), String> {
    if css.len() > MAX_CSS_BYTES {
        return Err("QuickCSS exceeds size limit".to_owned());
    }
    let path = quick_css_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("css.tmp");
    fs::write(&tmp, css).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    bump_theme_revision();
    Ok(())
}

pub fn prepare_themes_folder() -> std::io::Result<PathBuf> {
    static INITIALIZED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    let dir = themes_dir_path();
    let mut initialized = INITIALIZED.lock().unwrap_or_else(|e| e.into_inner());
    if initialized.as_ref() == Some(&dir) && dir.is_dir() {
        return Ok(dir);
    }
    fs::create_dir_all(&dir)?;
    let marker = dir.join(".equicord-presets-v1");
    if !marker.try_exists()? {
        for preset in &PRESETS {
            let path = dir.join(preset.file);
            match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    use std::io::Write;
                    if let Err(error) = file.write_all(preset.css.as_bytes()) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(error);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        fs::File::create(marker)?;
        bump_theme_revision();
    }
    *initialized = Some(dir.clone());
    Ok(dir)
}

pub fn list_themes() -> Vec<String> {
    let dir = prepare_themes_folder().unwrap_or_else(|_| themes_dir_path());
    let Ok(read) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name.ends_with(".css") && entry.file_type().is_ok_and(|t| t.is_file())).then_some(name)
        })
        .collect();
    names.sort();
    names
}

pub fn read_theme(name: &str) -> Result<String, String> {
    let file = sanitize_theme_name(name)?;
    fs::read_to_string(themes_dir_path().join(file)).map_err(|e| e.to_string())
}

pub fn write_theme(name: &str, css: &str) -> Result<(), String> {
    if css.len() > MAX_CSS_BYTES {
        return Err("theme exceeds size limit".to_owned());
    }
    let file = sanitize_theme_name(name)?;
    let dir = themes_dir_path();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(file);
    let tmp = path.with_extension("css.tmp");
    fs::write(&tmp, css).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    bump_theme_revision();
    Ok(())
}

pub fn delete_theme(name: &str) -> Result<(), String> {
    let file = sanitize_theme_name(name)?;
    fs::remove_file(themes_dir_path().join(&file)).map_err(|e| e.to_string())?;
    set_theme_enabled(&file, false);
    bump_theme_revision();
    Ok(())
}

fn selected_theme(value: Option<&Value>) -> Option<&str> {
    value?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|name| !name.is_empty())
}

fn active_theme() -> Option<String> {
    settings_model::with_read(|values| selected_theme(values.get(ENABLED_THEMES_KEY)).map(str::to_owned))
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_theme_enabled(file: &str) -> bool {
    settings_model::with_read(|values| selected_theme(values.get(ENABLED_THEMES_KEY)) == Some(file))
}

pub fn set_theme_enabled(file: &str, enabled: bool) {
    ensure_settings_listener();
    settings_model::update(ENABLED_THEMES_KEY, |saved| {
        if enabled {
            Some(json!([file]))
        } else if selected_theme(saved) == Some(file) {
            Some(json!([]))
        } else {
            None
        }
    });
}

/// Parse BetterDiscord / Vencord / Equicord `/** @name ... @author ... */` header metadata.
pub fn parse_theme_meta(file: &str, css: &str) -> ThemeMeta {
    let mut meta = ThemeMeta {
        file: file.to_owned(),
        name: file
            .strip_suffix(".theme.css")
            .or_else(|| file.strip_suffix(".css"))
            .unwrap_or(file)
            .to_owned(),
        author: "Unknown".to_owned(),
        description: "Local CSS theme.".to_owned(),
        version: String::new(),
        source: String::new(),
        enabled: false,
    };
    if let Some(start) = css.find("/**") {
        if let Some(end_rel) = css[start + 3..].find("*/") {
            let block = &css[start + 3..start + 3 + end_rel];
            for raw_line in block.lines() {
                let line = raw_line.trim().trim_start_matches('*').trim();
                let Some(rest) = line.strip_prefix('@') else {
                    continue;
                };
                let Some((key, val)) = rest.split_once(char::is_whitespace) else {
                    continue;
                };
                let val = val.trim();
                if val.is_empty() {
                    continue;
                }
                match key.to_ascii_lowercase().as_str() {
                    "name" => meta.name = val.to_owned(),
                    "author" => meta.author = val.to_owned(),
                    "description" => meta.description = val.to_owned(),
                    "version" => meta.version = val.to_owned(),
                    "source" | "website" if meta.source.is_empty() => meta.source = val.to_owned(),
                    _ => {}
                }
            }
        }
    }
    meta
}

pub fn list_theme_metas() -> Vec<ThemeMeta> {
    let selected = active_theme();
    let mut metas: Vec<_> = list_themes()
        .into_iter()
        .map(|file| {
            let css = read_theme(&file).unwrap_or_default();
            parse_theme_meta(&file, &css)
        })
        .collect();

    for url in theme_links() {
        let path = url.split(['?', '#']).next().unwrap_or(&url);
        let name = path.rsplit('/').find(|part| !part.is_empty()).unwrap_or(path);
        let css = cached_online_theme(&url);
        let mut meta = parse_theme_meta(name, css.as_deref().unwrap_or(""));
        if css.is_none() {
            meta.description = "Waiting for the theme to download.".to_owned();
        }
        if !meta.source.starts_with("https://") {
            meta.source = url.clone();
        }
        meta.file = url;
        metas.push(meta);
    }
    for meta in &mut metas {
        meta.enabled = selected.as_deref() == Some(&meta.file);
    }
    metas
}

pub fn theme_links() -> Vec<String> {
    settings_model::value(THEME_LINKS_KEY)
        .and_then(|v| v.as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub fn add_theme_link(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    if !url.starts_with("https://") {
        return Err("Theme link must start with https://".to_owned());
    }
    let mut links = theme_links();
    if !links.iter().any(|l| l == url) {
        links.push(url.to_owned());
        settings_model::put(
            THEME_LINKS_KEY,
            Value::Array(links.into_iter().map(Value::String).collect()),
        );
        if ONLINE_SYNC_RUNNING.load(Ordering::Acquire) {
            ONLINE_SYNC_PENDING.store(true, Ordering::SeqCst);
        }
        bump_theme_revision();
    }
    Ok(url.to_owned())
}

pub fn remove_theme_link(url: &str) {
    let mut links = theme_links();
    links.retain(|l| l != url);
    settings_model::put(
        THEME_LINKS_KEY,
        Value::Array(links.into_iter().map(Value::String).collect()),
    );
    set_theme_enabled(url, false);
    if let Ok(mut cache) = ONLINE_CACHE.write() {
        cache.remove(url);
    }
    bump_theme_revision();
}

pub fn cached_online_theme(url: &str) -> Option<String> {
    if let Ok(cache) = ONLINE_CACHE.read() {
        if let Some(css) = cache.get(url) {
            return Some(css.clone());
        }
    }
    let path = url_cache_file(url);
    let css = fs::read_to_string(path).ok()?;
    if let Ok(mut cache) = ONLINE_CACHE.write() {
        cache.insert(url.to_owned(), css.clone());
    }
    Some(css)
}

fn write_atomic(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".tmp.{pid}.{seq}"));
    let tmp = PathBuf::from(tmp_os);
    fs::write(&tmp, contents)?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Download all configured HTTPS `themeLinks` in a background thread and cache them on disk.
pub fn sync_online_themes_async() {
    if theme_links().is_empty() {
        return;
    }
    ONLINE_SYNC_PENDING.store(true, Ordering::SeqCst);
    if ONLINE_SYNC_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                ONLINE_SYNC_RUNNING.store(false, Ordering::SeqCst);
            }
        }
        let mut guard = Some(ResetGuard);
        let _ = fs::create_dir_all(online_cache_dir());
        loop {
            ONLINE_SYNC_PENDING.store(false, Ordering::SeqCst);
            let links = theme_links();
            for url in links {
                if !url.starts_with("https://") {
                    continue;
                }
                #[cfg(any(windows, target_os = "macos"))]
                let bytes = crate::api::rest::download_https(&url);
                #[cfg(not(any(windows, target_os = "macos")))]
                let bytes: Option<Vec<u8>> = None;
                if let Some(bytes) = bytes {
                    if bytes.len() <= MAX_CSS_BYTES {
                        if let Ok(css) = String::from_utf8(bytes) {
                            if !theme_links().iter().any(|l| l == &url) {
                                continue;
                            }
                            let _ = write_atomic(&url_cache_file(&url), &css);
                            if !theme_links().iter().any(|l| l == &url) {
                                continue;
                            }
                            if let Ok(mut cache) = ONLINE_CACHE.write() {
                                cache.insert(url, css);
                            }
                            bump_theme_revision();
                        }
                    }
                }
            }
            if ONLINE_SYNC_PENDING.load(Ordering::SeqCst) {
                continue;
            }
            drop(guard.take());
            if ONLINE_SYNC_PENDING.load(Ordering::SeqCst) && !ONLINE_SYNC_RUNNING.swap(true, Ordering::SeqCst) {
                guard = Some(ResetGuard);
                continue;
            }
            break;
        }
    });
}

/// Apply the selected theme, then QuickCSS and enabled plugin styles.
pub fn active_css() -> String {
    let mut combined = String::new();
    if let Some(theme) = active_theme() {
        let css = if theme.starts_with("https://") {
            theme_links()
                .contains(&theme)
                .then(|| cached_online_theme(&theme))
                .flatten()
        } else {
            read_theme(&theme).ok()
        };
        if let Some(css) = css {
            combined.push_str(&css);
            combined.push('\n');
        }
    }
    if settings_model::get("useQuickCss") {
        let q = get_quick_css();
        if !q.is_empty() {
            combined.push_str(&q);
            combined.push('\n');
        }
    }
    if let Ok(list) = PLUGIN_STYLES.read() {
        for s in list.iter().filter(|s| s.enabled) {
            combined.push_str(&s.css);
            combined.push('\n');
        }
    }
    combined
}

fn selector_matches_mode(selector_list: &str, is_light: bool) -> bool {
    let trimmed = selector_list.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("@media") {
        let wants_light = lower.contains("prefers-color-scheme") && lower.contains("light");
        let wants_dark = lower.contains("prefers-color-scheme") && lower.contains("dark");
        return match (wants_light, wants_dark) {
            (true, false) => is_light,
            (false, true) => !is_light,
            _ => true,
        };
    }
    // Check comma-separated selectors: block applies if ANY selector matches the active mode.
    for part in lower.split(',') {
        let part = part.trim();
        let has_light = part.contains(".theme-light");
        let has_dark = part.contains(".theme-dark")
            || part.contains(".theme-darker")
            || part.contains(".theme-midnight")
            || part.contains(".theme-onyx")
            || part.contains(".theme-ash");
        let matches = match (has_light, has_dark) {
            (true, false) => is_light,
            (false, true) => !is_light,
            _ => true,
        };
        if matches {
            return true;
        }
    }
    false
}

/// Extract `--custom-property: value;` declarations from CSS (skipping block comments)
/// while respecting `.theme-dark` / `.theme-light` and `@media (prefers-color-scheme: ...)` blocks.
pub fn parse_css_variables_for_mode(css: &str, is_light: bool) -> BTreeMap<String, String> {
    let mut vars = BTreeMap::new();
    let bytes = css.as_bytes();
    let mut cleaned = String::with_capacity(css.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            let ch = css[i..].chars().next().unwrap_or(' ');
            cleaned.push(ch);
            i += ch.len_utf8();
        }
    }

    let mut stack: Vec<bool> = Vec::new();
    let mut buf = String::new();
    let mut in_quote: Option<char> = None;
    let mut escaped = false;

    let flush_decl = |raw: &str, active: bool, vars: &mut BTreeMap<String, String>| {
        if !active {
            return;
        }
        let decl = raw.trim();
        if !decl.starts_with("--") {
            return;
        }
        let Some((name, val)) = decl.split_once(':') else {
            return;
        };
        let name = name.trim();
        let val = strip_important(val);
        if !name.is_empty() && !val.is_empty() {
            vars.insert(name.to_owned(), val.to_owned());
        }
    };

    for ch in cleaned.chars() {
        if let Some(q) = in_quote {
            buf.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                in_quote = Some(ch);
                buf.push(ch);
            }
            '{' => {
                let parent_active = stack.last().copied().unwrap_or(true);
                let active = parent_active && selector_matches_mode(&buf, is_light);
                stack.push(active);
                buf.clear();
            }
            '}' => {
                let active = stack.last().copied().unwrap_or(true);
                flush_decl(&buf, active, &mut vars);
                buf.clear();
                stack.pop();
            }
            ';' => {
                let active = stack.last().copied().unwrap_or(true);
                flush_decl(&buf, active, &mut vars);
                buf.clear();
            }
            _ => buf.push(ch),
        }
    }
    let active = stack.last().copied().unwrap_or(true);
    flush_decl(&buf, active, &mut vars);
    vars
}

fn rgb_to_hsla(r: f32, g: f32, b: f32, a: f32) -> [f32; 4] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-6 {
        return [0.0, 0.0, l, a];
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    [h, s, l, a]
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0)]
}

const MAX_RESOLVED_VAR_LEN: usize = 64 << 10;
const MAX_RESOLVED_VAR_STEPS: usize = 256;

fn strip_important(mut val: &str) -> &str {
    loop {
        let trimmed = val.trim();
        if let Some(prefix_len) = trimmed.len().checked_sub(10) {
            if trimmed.is_char_boundary(prefix_len) && trimmed[prefix_len..].eq_ignore_ascii_case("!important") {
                val = &trimmed[..prefix_len];
                continue;
            }
        }
        return trimmed;
    }
}

fn push_capped(out: &mut String, s: &str) -> bool {
    let rem = MAX_RESOLVED_VAR_LEN.saturating_sub(out.len());
    if rem == 0 {
        return false;
    }
    if s.len() <= rem {
        out.push_str(s);
        true
    } else {
        let mut end = rem;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        out.push_str(&s[..end]);
        false
    }
}

fn resolve_css_vars_into(vars: &BTreeMap<String, String>, raw: &str, depth: u8, steps: &mut usize, out: &mut String) {
    if *steps >= MAX_RESOLVED_VAR_STEPS || out.len() >= MAX_RESOLVED_VAR_LEN {
        return;
    }
    *steps += 1;
    let raw = strip_important(raw);
    if depth == 0 || !raw.contains("var(") {
        let _ = push_capped(out, raw);
        return;
    }
    let mut rest = raw;
    while let Some(idx) = rest.find("var(") {
        if *steps >= MAX_RESOLVED_VAR_STEPS || !push_capped(out, &rest[..idx]) {
            return;
        }
        let after = &rest[idx + 4..];
        let mut parens = 1usize;
        let mut end = None;
        for (i, ch) in after.char_indices() {
            match ch {
                '(' => parens += 1,
                ')' => {
                    parens -= 1;
                    if parens == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end_idx) = end else {
            let _ = push_capped(out, &rest[idx..]);
            return;
        };
        let inside = after[..end_idx].trim();
        let (var_name, fallback) = match inside.split_once(',') {
            Some((n, fb)) => (n.trim(), Some(fb.trim())),
            None => (inside, None),
        };
        if let Some(target) = vars.get(var_name) {
            resolve_css_vars_into(vars, target, depth - 1, steps, out);
        } else if let Some(fb) = fallback {
            resolve_css_vars_into(vars, fb, depth - 1, steps, out);
        } else {
            *steps += 1;
        }
        if *steps >= MAX_RESOLVED_VAR_STEPS || out.len() >= MAX_RESOLVED_VAR_LEN {
            return;
        }
        rest = &after[end_idx + 1..];
    }
    let _ = push_capped(out, rest);
}

fn resolve_css_vars(vars: &BTreeMap<String, String>, raw: &str, depth: u8) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_RESOLVED_VAR_LEN));
    let mut steps = 0usize;
    resolve_css_vars_into(vars, raw, depth, &mut steps, &mut out);
    out
}

fn parse_css_alpha(raw: &str) -> Option<f32> {
    if let Some(pct) = raw.strip_suffix('%') {
        pct.parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| (v / 100.0).clamp(0.0, 1.0))
    } else {
        raw.parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
    }
}

/// Parse `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)` into `(HSLA, RGB)`.
pub fn parse_css_color(raw: &str) -> Option<([f32; 4], [f32; 3])> {
    let s = strip_important(raw);
    if let Some(hex) = s.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        let (r, g, b, a) = match hex.len() {
            3 => {
                let d = |i| {
                    u8::from_str_radix(&hex[i..i + 1], 16)
                        .ok()
                        .map(|v| (v * 17) as f32 / 255.0)
                };
                (d(0)?, d(1)?, d(2)?, 1.0)
            }
            4 => {
                let d = |i| {
                    u8::from_str_radix(&hex[i..i + 1], 16)
                        .ok()
                        .map(|v| (v * 17) as f32 / 255.0)
                };
                (d(0)?, d(1)?, d(2)?, d(3)?)
            }
            6 => {
                let d = |i| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(|v| v as f32 / 255.0);
                (d(0)?, d(2)?, d(4)?, 1.0)
            }
            8 => {
                let d = |i| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(|v| v as f32 / 255.0);
                (d(0)?, d(2)?, d(4)?, d(6)?)
            }
            _ => return None,
        };
        return Some((rgb_to_hsla(r, g, b, a), [r, g, b]));
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|t| t.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split([',', '/', ' ']).filter(|p| !p.is_empty()).collect();
        if parts.len() >= 3 {
            let r = parts[0]
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())?
                .clamp(0.0, 255.0)
                / 255.0;
            let g = parts[1]
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())?
                .clamp(0.0, 255.0)
                / 255.0;
            let b = parts[2]
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())?
                .clamp(0.0, 255.0)
                / 255.0;
            let a = match parts.get(3) {
                Some(v) => parse_css_alpha(v)?,
                None => 1.0,
            };
            return Some((rgb_to_hsla(r, g, b, a), [r, g, b]));
        }
    }
    if let Some(inner) = lower
        .strip_prefix("hsla(")
        .or_else(|| lower.strip_prefix("hsl("))
        .and_then(|t| t.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split([',', '/', ' ']).filter(|p| !p.is_empty()).collect();
        if parts.len() >= 3 {
            let h = parts[0]
                .trim_end_matches("deg")
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())?
                .rem_euclid(360.0)
                / 360.0;
            let sat = parts[1]
                .trim_end_matches('%')
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())?
                .clamp(0.0, 100.0)
                / 100.0;
            let lig = parts[2]
                .trim_end_matches('%')
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())?
                .clamp(0.0, 100.0)
                / 100.0;
            let a = match parts.get(3) {
                Some(v) => parse_css_alpha(v)?,
                None => 1.0,
            };
            return Some(([h, sat, lig, a], hsl_to_rgb(h, sat, lig)));
        }
    }
    None
}

#[cfg(any(test, target_os = "macos"))]
pub fn active_palette() -> ThemePalette {
    active_palette_for_mode(host_light_mode())
}

pub fn active_palette_for_mode(is_light: bool) -> ThemePalette {
    let css = active_css();
    if css.is_empty() {
        return ThemePalette::default();
    }
    let vars = parse_css_variables_for_mode(&css, is_light);
    palette_from_vars(vars)
}

fn palette_from_vars(vars: BTreeMap<String, String>) -> ThemePalette {
    let pick = |keys: &[&str]| -> Option<([f32; 4], [f32; 3])> {
        for &k in keys {
            if let Some(val) = vars.get(k) {
                let resolved = resolve_css_vars(&vars, val, 8);
                if let Some(parsed) = parse_css_color(&resolved) {
                    return Some(parsed);
                }
            }
        }
        None
    };
    // Support ClientTheme's `--theme-h` / `--theme-s` / `--theme-l` custom variables when
    // explicit `--background-*` tokens are not provided.
    let client_theme_hsl = || -> Option<([f32; 4], [f32; 3])> {
        let h_raw = vars.get("--theme-h")?;
        let s_raw = vars.get("--theme-s")?;
        let l_raw = vars.get("--theme-l")?;
        let h = resolve_css_vars(&vars, h_raw, 4)
            .trim()
            .trim_end_matches("deg")
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())?
            .rem_euclid(360.0)
            / 360.0;
        let s = resolve_css_vars(&vars, s_raw, 4)
            .trim()
            .trim_end_matches('%')
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())?
            .clamp(0.0, 100.0)
            / 100.0;
        let l = resolve_css_vars(&vars, l_raw, 4)
            .trim()
            .trim_end_matches('%')
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())?
            .clamp(0.0, 100.0)
            / 100.0;
        Some(([h, s, l, 1.0], hsl_to_rgb(h, s, l)))
    };
    let ct_base = client_theme_hsl();
    let bg_primary = pick(&[
        "--background-primary",
        "--bg-base-primary",
        "--background-base-lower",
        "--bg-overlay-chat",
    ])
    .or(ct_base);
    let bg_secondary = pick(&[
        "--background-secondary",
        "--background-secondary-alt",
        "--bg-base-secondary",
        "--background-base-low",
        "--background-tertiary",
        "--bg-base-tertiary",
    ])
    .or_else(|| {
        ct_base.map(|([h, s, l, a], _)| {
            let l2 = (l * 0.85).clamp(0.0, 1.0);
            ([h, s, l2, a], hsl_to_rgb(h, s, l2))
        })
    });
    let bg_tertiary = pick(&[
        "--background-tertiary",
        "--bg-base-tertiary",
        "--background-base-lowest",
    ]);
    let surface_card = pick(&[
        "--background-floating",
        "--background-surface-high",
        "--background-surface-higher",
        "--card-primary-bg",
        "--modal-background",
    ]);
    let border = pick(&[
        "--background-modifier-accent",
        "--border-subtle",
        "--border-normal",
        "--border-faint",
        "--border-strong",
    ]);
    let accent = pick(&[
        "--brand-500",
        "--brand-experiment",
        "--accent-color",
        "--control-brand-foreground",
    ])
    .or_else(|| {
        ct_base.map(|([h, s, _l, a], _)| {
            let s2 = (s * 1.2).clamp(0.35, 0.95);
            let l2 = 0.62;
            ([h, s2, l2, a], hsl_to_rgb(h, s2, l2))
        })
    });
    let header = pick(&["--header-primary", "--text-strong", "--interactive-active"]);
    let text = pick(&["--text-normal", "--text-primary", "--text-default", "--header-primary"]);
    let muted = pick(&[
        "--text-muted",
        "--text-secondary",
        "--channels-default",
        "--header-secondary",
        "--interactive-muted",
    ]);
    let window_bg = bg_tertiary.or(bg_primary).or(bg_secondary);
    ThemePalette {
        bg_rgb: window_bg.map(|(_, rgb)| rgb),
        bg_primary_rgb: bg_primary.map(|(_, rgb)| rgb),
        bg_secondary_rgb: bg_secondary.map(|(_, rgb)| rgb),
        bg_tertiary_rgb: bg_tertiary.map(|(_, rgb)| rgb),
        surface_rgb: surface_card.map(|(_, rgb)| rgb),
        border_rgb: border.map(|(_, rgb)| rgb),
        header_rgb: header.map(|(_, rgb)| rgb),
        accent_rgb: accent.map(|(_, rgb)| rgb),
        text_rgb: text.map(|(_, rgb)| rgb),
        muted_rgb: muted.map(|(_, rgb)| rgb),
    }
}

pub fn reload_themes() {
    bump_theme_revision();
}

static WATCHER_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn file_stamp(path: &std::path::Path) -> Option<(u64, u128)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some((meta.len(), mtime))
}

#[allow(clippy::type_complexity)]
fn styles_disk_fingerprint() -> (Option<(u64, u128)>, Vec<(String, u64, u128)>) {
    let qcss = file_stamp(&quick_css_file_path());
    let mut themes = Vec::new();
    if let Ok(entries) = fs::read_dir(themes_dir_path()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("css") {
                if let (Some(name), Some((len, mtime))) = (
                    path.file_name().and_then(|n| n.to_str()).map(str::to_owned),
                    file_stamp(&path),
                ) {
                    themes.push((name, len, mtime));
                }
            }
        }
    }
    themes.sort();
    (qcss, themes)
}

/// Watch `quickCss.css` and `themes/*.css` in a lightweight background thread
/// so external editor edits live-reload `ManaTheme` and the Themes UI automatically.
pub fn start_watcher() {
    ensure_settings_listener();
    if WATCHER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        if let Err(error) = prepare_themes_folder() {
            crate::log(&format!("themes: preparing the themes folder failed: {error}"));
        }
        let mut last = styles_disk_fingerprint();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            let next = styles_disk_fingerprint();
            if next != last {
                last = next;
                reload_themes();
            }
        }
    });
}

pub fn register_style(owner: &str, id: &str, css: &str) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("style id is required".to_owned());
    }
    if css.len() > MAX_CSS_BYTES {
        return Err("stylesheet exceeds size limit".to_owned());
    }
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    list.retain(|s| !(s.owner == owner && s.id == id));
    list.push(PluginStyle {
        owner: owner.to_owned(),
        id: id.to_owned(),
        css: css.to_owned(),
        enabled: true,
    });
    drop(list);
    bump_theme_revision();
    Ok(())
}

pub fn set_style_enabled(owner: &str, id: &str, enabled: bool) -> bool {
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    if let Some(style) = list.iter_mut().find(|s| s.owner == owner && s.id == id) {
        style.enabled = enabled;
        drop(list);
        bump_theme_revision();
        true
    } else {
        false
    }
}

pub fn unregister_style(owner: &str, id: &str) -> bool {
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    let before = list.len();
    list.retain(|s| !(s.owner == owner && s.id == id));
    let changed = list.len() != before;
    drop(list);
    if changed {
        bump_theme_revision();
    }
    changed
}

pub fn clear_owner(owner: &str) {
    let mut list = PLUGIN_STYLES.write().unwrap_or_else(|e| e.into_inner());
    let before = list.len();
    list.retain(|s| s.owner != owner);
    let changed = list.len() != before;
    drop(list);
    if changed {
        bump_theme_revision();
    }
}

pub fn list_styles() -> Value {
    let list = PLUGIN_STYLES.read().unwrap_or_else(|e| e.into_inner());
    Value::Array(
        list.iter()
            .map(|s| {
                json!({
                    "owner": s.owner,
                    "id": s.id,
                    "css": s.css,
                    "enabled": s.enabled,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_css_themes_and_plugin_styles_round_trip() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-styles-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        std::env::set_var("EQUICORD_HOME", &tmp);

        set_quick_css("/* test */\n:root { --brand-500: #cba6f7; }").unwrap();
        assert_eq!(get_quick_css(), "/* test */\n:root { --brand-500: #cba6f7; }");

        let preset_file = "catppuccin-mocha.theme.css";
        set_theme_enabled(preset_file, true);
        assert!(is_theme_enabled(preset_file));
        let midnight = "midnight.theme.css";
        write_theme(midnight, "/**\n * @name Custom Midnight\n */").unwrap();
        let metas = list_theme_metas();
        assert!(metas
            .iter()
            .any(|meta| meta.file == midnight && meta.name == "Custom Midnight"));
        assert_eq!(metas.len(), PRESETS.len());
        let meta = metas.iter().find(|meta| meta.file == preset_file).unwrap();
        assert_eq!(meta.name, "Catppuccin Mocha");
        assert_eq!(meta.author, "Catppuccin");
        assert!(meta.enabled);
        assert_eq!(list_themes().len(), PRESETS.len());
        assert!(themes_dir_path().join(preset_file).is_file());

        let pal = active_palette();
        assert!(pal.bg_secondary_rgb.is_some());
        assert!(pal.accent_rgb.is_some());
        assert!(pal.bg_rgb.is_some());
        assert!(active_css().contains("--background-primary: #1e1e2e"));

        let url = "https://example.com/theme.css";
        assert!(add_theme_link("http://insecure.example/a.css").is_err());
        add_theme_link(url).unwrap();
        ONLINE_CACHE
            .write()
            .unwrap()
            .insert(url.to_owned(), ":root { --online: 1; }".to_owned());
        assert_eq!(theme_links(), vec![url]);
        assert!(!active_css().contains("--online"));

        assert!(write_theme("../escape", "bad").is_err());
        write_theme("local", ":root { --local: 1; }").unwrap();
        let local = "local.theme.css";
        settings_model::put(ENABLED_THEMES_KEY, json!([local, preset_file]));
        assert_eq!(list_theme_metas().iter().filter(|meta| meta.enabled).count(), 1);
        assert!(active_css().contains("--local"));
        assert!(!active_css().contains("--background-primary"));

        set_theme_enabled(url, true);
        set_theme_enabled(local, false);
        assert!(is_theme_enabled(url));
        assert!(!is_theme_enabled(local));
        assert!(!is_theme_enabled(preset_file));
        assert!(active_css().contains("--online"));
        assert!(!active_css().contains("--local"));

        remove_theme_link(url);
        assert!(theme_links().is_empty());
        assert!(!is_theme_enabled(url));
        assert!(!active_css().contains("--online"));
        delete_theme(local).unwrap();
        set_theme_enabled(preset_file, true);
        delete_theme(preset_file).unwrap();
        let before_reload = theme_revision();
        reload_themes();
        assert!(theme_revision() > before_reload);
        assert!(!is_theme_enabled(preset_file));
        assert!(!active_css().contains("--background-primary"));
        assert_eq!(list_theme_metas().len(), PRESETS.len() - 1);
        assert!(!themes_dir_path().join(preset_file).exists());

        assert!(parse_css_color("#fff").is_some());
        assert!(parse_css_color("rgba(88, 101, 242, 0.9)").is_some());
        let (_, hsl_rgb) = parse_css_color("hsl(240, 100%, 50%)").unwrap();
        assert!(hsl_rgb[0] < 0.01 && hsl_rgb[1] < 0.01 && hsl_rgb[2] > 0.99);
        assert!(parse_css_color("hsl(235, 86%, 65%)").is_some());

        register_style("StyleTest", "main", ".x { display: none; }").unwrap();
        assert!(set_style_enabled("StyleTest", "main", false));
        assert!(list_styles()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "main" && s["enabled"] == false));
        clear_owner("StyleTest");
        assert!(list_styles()
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["owner"] != "StyleTest"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn theme_dark_and_light_selectors_do_not_clobber_each_other() {
        let css = r#"
            :root {
                --brand-500: #cba6f7;
                --border-subtle: #45475a;
            }
            .theme-dark {
                --background-primary: #1e1e2e;
                --background-floating: #181825;
                --text-normal: #cdd6f4;
            }
            .theme-light {
                --background-primary: #eff1f5;
                --background-floating: #e6e9ef;
                --text-normal: #4c4f69;
            }
        "#;
        let dark_vars = parse_css_variables_for_mode(css, false);
        assert_eq!(
            dark_vars.get("--background-primary").map(String::as_str),
            Some("#1e1e2e")
        );
        assert_eq!(dark_vars.get("--text-normal").map(String::as_str), Some("#cdd6f4"));
        assert_eq!(dark_vars.get("--brand-500").map(String::as_str), Some("#cba6f7"));

        let light_vars = parse_css_variables_for_mode(css, true);
        assert_eq!(
            light_vars.get("--background-primary").map(String::as_str),
            Some("#eff1f5")
        );
        assert_eq!(light_vars.get("--text-normal").map(String::as_str), Some("#4c4f69"));
        assert_eq!(light_vars.get("--brand-500").map(String::as_str), Some("#cba6f7"));

        let pal = palette_from_vars(dark_vars);
        assert!(pal.surface_rgb.is_some());
        assert!(pal.border_rgb.is_some());
    }
}
