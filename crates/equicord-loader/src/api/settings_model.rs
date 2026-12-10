// Native mirror of Equicord's settings. Stored flat in home()/settings/settings.json,
// keyed by their path in Equicord's settings.json.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

use serde_json::Value;

use crate::home;
use crate::utils::files;
use crate::utils::sync::lock;

// The longest text a setting holds. Every save rewrites the whole file and the
// settings UI copies each value on every render.
pub const TEXT_LIMIT: usize = 64 << 10;

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub enum Literal {
    Bool(bool),
    Number(f64),
    Text(&'static str),
    Json(&'static Value),
}

impl Literal {
    pub fn value(self) -> Value {
        match self {
            Literal::Bool(value) => Value::Bool(value),
            Literal::Number(value) => Value::from(value),
            Literal::Text(value) => Value::from(value),
            Literal::Json(value) => value.clone(),
        }
    }

    fn accepts(self, value: &Value) -> bool {
        match self {
            Literal::Bool(_) => value.is_boolean(),
            Literal::Number(_) => value.is_number(),
            Literal::Text(_) => value.as_str().is_some_and(|text| text.len() <= TEXT_LIMIT),
            Literal::Json(_) => serde_json::to_string(value).is_ok_and(|text| text.len() <= TEXT_LIMIT),
        }
    }

    // 1 and 1.0 are different JSON values but the same setting.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn is(self, value: &Value) -> bool {
        match self {
            Literal::Number(number) => value.as_f64() == Some(number),
            Literal::Bool(_) | Literal::Text(_) | Literal::Json(_) => self.value() == *value,
        }
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Choice {
    pub label: &'static str,
    pub value: Literal,
}

// What a setting offers to pick from.
#[derive(Clone, Copy)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Choices {
    // Nothing, any value of the default's type fits.
    Free,
    // One of these values and no other.
    Options(&'static [Choice]),
    // Marks on a scale. Any value of the default's type fits.
    Marks(&'static [Choice]),
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Choices {
    pub fn list(self) -> &'static [Choice] {
        match self {
            Choices::Free => &[],
            Choices::Options(list) | Choices::Marks(list) => list,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Kind {
    Plain,
    BigInt,
    Textarea,
    Color,
    Keybind,
    List,
    // Rows of two strings: [["key", "value"], ...].
    KeyValue { value_placeholder: &'static str },
    Custom,
    Button { label: &'static str, danger: bool },
    Info { color: Option<&'static str> },
}

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Setting {
    pub key: &'static str,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub label: &'static str,
    pub description: &'static str,
    pub default: Literal,
    pub choices: Choices,
    pub restart_needed: bool,
    pub hidden: bool,
    pub requires: Option<&'static str>,
    pub kind: Kind,
    pub placeholder: &'static str,
    pub validated: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Setting {
    pub fn value(&self) -> Value {
        value(self.key)
            .filter(|value| self.accepts(value))
            .unwrap_or_else(|| self.default.value())
    }

    pub fn accepts(&self, value: &Value) -> bool {
        let fits = match self.kind {
            Kind::Plain | Kind::Textarea | Kind::Color | Kind::Keybind | Kind::Custom => true,
            Kind::BigInt => value.as_str().is_some_and(|text| big_int(text).is_some()),
            Kind::List => value.as_array().is_some_and(|items| items.iter().all(Value::is_string)),
            Kind::KeyValue { .. } => value.as_array().is_some_and(|rows| rows.iter().all(pair)),
            Kind::Button { .. } | Kind::Info { .. } => false,
        };
        fits && match self.choices {
            Choices::Free | Choices::Marks(_) => self.default.accepts(value),
            Choices::Options(list) => list.iter().any(|choice| choice.value.is(value)),
        }
    }

    pub fn stored(&self) -> bool {
        !matches!(self.kind, Kind::Button { .. } | Kind::Info { .. })
    }
}

fn pair(row: &Value) -> bool {
    row.as_array()
        .is_some_and(|pair| pair.len() == 2 && pair.iter().all(Value::is_string))
}

// "-12" for " -012 ", up to 40 digits.
pub fn big_int(text: &str) -> Option<String> {
    let text = text.trim();
    let (sign, digits) = text.strip_prefix('-').map_or(("", text), |digits| ("-", digits));
    if digits.is_empty() || digits.len() > 40 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let digits = digits.trim_start_matches('0');
    Some(match digits {
        "" => "0".to_owned(),
        _ => format!("{sign}{digits}"),
    })
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn hex_color(text: &str) -> bool {
    let hex = text.strip_prefix('#').unwrap_or(text);
    matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

// "Shift + Ctrl + K" as "ctrl+shift+k".
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn keybind(text: &str) -> Option<String> {
    const MODIFIERS: [(&str, &[&str]); 4] = [
        ("ctrl", &["ctrl", "control"]),
        ("alt", &["alt", "option"]),
        ("shift", &["shift"]),
        ("meta", &["meta", "cmd", "command", "super", "win"]),
    ];
    let mut held = [false; 4];
    let mut key = None;
    for part in text.split('+').map(|part| part.trim().to_lowercase()) {
        match MODIFIERS.iter().position(|(_, names)| names.contains(&part.as_str())) {
            Some(at) => held[at] = true,
            None if part.is_empty() || key.is_some() => return None,
            None => key = Some(part),
        }
    }
    let mut parts: Vec<&str> = MODIFIERS
        .iter()
        .zip(held)
        .filter(|(_, held)| *held)
        .map(|((name, _), _)| *name)
        .collect();
    parts.push(key.as_deref()?);
    Some(parts.join("+"))
}

pub struct Toggle {
    pub key: &'static str,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub label: &'static str,
    pub default: bool,
}

impl Toggle {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn get(&self) -> bool {
        get_or(self.key, self.default)
    }
}

pub const QUICK_CSS: Toggle = Toggle {
    key: "useQuickCss",
    label: "Enable Custom CSS",
    default: true,
};

pub const ONLINE_THEMES: Toggle = Toggle {
    key: "enableOnlineThemes",
    label: "Enable Online Themes",
    default: true,
};

pub const ANALYTICS: Toggle = Toggle {
    key: "plugins.NoTrack.disableAnalytics",
    label: "Block Discord Analytics",
    default: true,
};

pub const CTRL_Q: Toggle = Toggle {
    key: "winCtrlQ",
    label: "Register Ctrl+Q to close Discord",
    default: false,
};

pub const AUTO_UPDATE: Toggle = Toggle {
    key: "autoUpdate",
    label: "Automatically update Equicord",
    default: true,
};

pub const AUTO_UPDATE_NOTIFICATION: Toggle = Toggle {
    key: "autoUpdateNotification",
    label: "Get notified when an automatic update completes",
    default: true,
};

pub const REACT_DEVTOOLS: Toggle = Toggle {
    key: "enableReactDevtools",
    label: "Enable React Developer Tools",
    default: false,
};

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub static TOGGLES: [Toggle; 7] = [
    QUICK_CSS,
    ONLINE_THEMES,
    ANALYTICS,
    AUTO_UPDATE,
    AUTO_UPDATE_NOTIFICATION,
    REACT_DEVTOOLS,
    CTRL_Q,
];

static STORE: OnceLock<RwLock<BTreeMap<String, Value>>> = OnceLock::new();
static LISTENERS: RwLock<Vec<fn(&str)>> = RwLock::new(Vec::new());
// Held by a writer from its change to the end of its file write, so files land
// in the order of the changes. Readers never take it.
static WRITER: Mutex<()> = Mutex::new(());
static DISK: Mutex<Disk> = Mutex::new(Disk::Known);
static SAVE_REFUSED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq)]
enum Disk {
    Known,
    Replaceable,
    Kept,
}

fn disk() -> Disk {
    *lock(&DISK)
}

fn mark(disk: Disk) {
    *lock(&DISK) = disk;
}

fn dir() -> PathBuf {
    home().join("settings")
}

fn load() -> BTreeMap<String, Value> {
    match fs::read(dir().join("settings.json")) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(values) => return values,
            Err(err) => {
                // The next save replaces the unreadable file.
                crate::log(&format!("settings: settings.json could not be read: {err}"));
                mark(Disk::Replaceable);
                if let Err(err) = fs::write(dir().join("settings.json.bad"), &bytes) {
                    mark(Disk::Kept);
                    crate::log(&format!(
                        "settings: no copy of the unreadable settings.json could be kept, so it is not replaced: {err}"
                    ));
                }
                return BTreeMap::new();
            }
        },
        Err(err) if err.kind() != ErrorKind::NotFound => {
            mark(Disk::Kept);
            crate::log(&format!(
                "settings: settings.json could not be read, so this run starts from defaults and saves nothing: {err}"
            ));
            return BTreeMap::new();
        }
        Err(_) => {}
    }
    let text = fs::read_to_string(dir().join("native.cfg")).unwrap_or_default();
    let values: BTreeMap<_, _> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), Value::Bool(v.trim() == "1")))
        .collect();
    if !values.is_empty() {
        save_logged(&text_of(&values));
    }
    values
}

fn store() -> &'static RwLock<BTreeMap<String, Value>> {
    STORE.get_or_init(|| RwLock::new(load()))
}

fn text_of(values: &BTreeMap<String, Value>) -> String {
    serde_json::to_string_pretty(values).unwrap_or_default()
}

fn save(text: &str) -> std::io::Result<()> {
    if disk() == Disk::Kept {
        return Err(std::io::Error::other(
            "the settings.json on disk was never read, so it is not replaced",
        ));
    }
    files::replace(&dir().join("settings.json"), text)
}

fn save_logged(text: &str) {
    if let Err(err) = save(text) {
        if disk() == Disk::Kept && SAVE_REFUSED.swap(true, Ordering::AcqRel) {
            return;
        }
        crate::log(&format!("settings: settings.json could not be saved: {err}"));
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn known() -> Result<(), &'static str> {
    store();
    match disk() {
        Disk::Known => Ok(()),
        Disk::Replaceable | Disk::Kept => Err(
            "settings.json could not be read when Discord started, so nothing was sent or exported. Restart Discord and try again.",
        ),
    }
}

pub fn get_or(key: &str, default: bool) -> bool {
    store()
        .read()
        .ok()
        .and_then(|values| values.get(key).and_then(Value::as_bool))
        .unwrap_or(default)
}

pub fn value(key: &str) -> Option<Value> {
    store().read().ok().and_then(|values| values.get(key).cloned())
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn set(key: &str, value: bool) {
    put(key, Value::Bool(value));
}

// Storing the value a key already has does nothing, so a change handler that
// writes its own setting back comes to rest.
pub fn put(key: &str, value: Value) {
    let writer = lock(&WRITER);
    let Ok(mut values) = store().write() else { return };
    if values.get(key) == Some(&value) {
        return;
    }
    values.insert(key.to_owned(), value);
    let text = text_of(&values);
    drop(values);
    save_logged(&text);
    drop(writer);
    notify(key);
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn on_change(listener: fn(&str)) {
    if let Ok(mut listeners) = LISTENERS.write() {
        listeners.push(listener);
    }
}

fn notify(key: &str) {
    let listeners = LISTENERS.read().map(|listeners| listeners.clone()).unwrap_or_default();
    for listener in listeners {
        listener(key);
    }
}

// Accepts a backup ({"settings": ...}) or a raw Equicord settings.json. Keys are
// JSON paths, so only the given keys are read. The store takes the values only
// once they are on disk, a failed write leaves it as it was. Returns how many
// settings the file holds. Only the ones whose value changes are saved and announced.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn import<K: AsRef<str>>(json: &Value, keys: impl IntoIterator<Item = (K, Literal)>) -> std::io::Result<usize> {
    let settings = json.get("settings").unwrap_or(json);
    let keys: Vec<(K, Literal)> = keys.into_iter().collect();
    let mut changed = Vec::new();
    let mut fitting = 0;
    let writer = lock(&WRITER);
    let mut values = store()
        .read()
        .map_err(|_| std::io::Error::other("the settings store is unusable"))?
        .clone();
    for (key, default) in keys {
        let Some(found) = key.as_ref().split('.').try_fold(settings, |node, part| node.get(part)) else {
            continue;
        };
        if !default.accepts(found) {
            crate::log(&format!(
                "settings: {} in the import is left out, its value does not fit the setting",
                key.as_ref()
            ));
            continue;
        }
        fitting += 1;
        if values.get(key.as_ref()) != Some(found) {
            values.insert(key.as_ref().to_owned(), found.clone());
            changed.push(key);
        }
    }
    if changed.is_empty() {
        return Ok(fitting);
    }
    save(&text_of(&values))?;
    if let Ok(mut stored) = store().write() {
        *stored = values;
    }
    drop(writer);
    for key in &changed {
        notify(key.as_ref());
    }
    Ok(fitting)
}

// No quickCss key, so desktop Equicord rejects the file instead of wiping its CSS.
// A key that runs through another key's value, or ends on another key's object,
// has no place in the tree and is left out.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn export<K: AsRef<str>>(keys: impl IntoIterator<Item = (K, Literal)>) -> Value {
    let mut settings = Value::Object(Default::default());
    for (key, default) in keys {
        let key = key.as_ref();
        let node = key.split('.').try_fold(&mut settings, |node, part| {
            if node.is_null() {
                *node = Value::Object(Default::default());
            }
            Some(node.as_object_mut()?.entry(part).or_insert(Value::Null))
        });
        match node {
            None => crate::log(&format!("settings: {key} is left out, it sits under another setting")),
            Some(node) if node.is_object() => {
                crate::log(&format!("settings: {key} is left out, other settings sit under it"))
            }
            Some(node) => *node = value(key).unwrap_or_else(|| default.value()),
        }
    }
    serde_json::json!({ "settings": settings })
}

#[cfg(test)]
fn toggle(toggle: &Toggle) -> bool {
    let now = !toggle.get();
    set(toggle.key, now);
    now
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Every test that uses the settings store shares the cached store and EQUICORD_HOME.
    pub(crate) static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(crate) struct Home {
        path: PathBuf,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Home {
        pub(crate) fn new(tag: &str) -> Home {
            let lock = lock(&LOCK);
            let path = std::env::temp_dir().join(format!("eq-{tag}-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            std::env::set_var("EQUICORD_HOME", &path);
            Home { path, _lock: lock }
        }
    }

    impl std::ops::Deref for Home {
        type Target = std::path::Path;

        fn deref(&self) -> &std::path::Path {
            &self.path
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn import_reads_equicord_paths_and_export_round_trips() {
        let _home = Home::new("settings");

        let json = serde_json::json!({
            "enableReactDevtools": true,
            "themeLinks": [],
            "plugins": { "NoTrack": { "enabled": true, "disableAnalytics": false } },
        });
        let keys = || TOGGLES.iter().map(|t| (t.key, Literal::Bool(t.default)));
        assert_eq!(import(&json, keys()).unwrap(), 2);
        assert!(REACT_DEVTOOLS.get());
        assert!(!ANALYTICS.get());

        let exported = export(keys());
        assert_eq!(exported["settings"]["plugins"]["NoTrack"]["disableAnalytics"], false);
        assert!(exported.get("quickCss").is_none());
        assert_eq!(import(&exported, keys()).unwrap(), TOGGLES.len());
        assert_eq!(load()["enableReactDevtools"], true);
    }

    #[test]
    fn export_leaves_out_a_key_that_collides_with_another() {
        let _home = Home::new("settings");
        let flag = Literal::Bool(true);
        let under = export([("plugins.Test.a", flag), ("plugins.Test.a.b", Literal::Text("x"))]);
        assert_eq!(
            under["settings"],
            serde_json::json!({ "plugins": { "Test": { "a": true } } })
        );
        let over = export([("plugins.Test.a.b", Literal::Text("x")), ("plugins.Test.a", flag)]);
        assert_eq!(
            over["settings"],
            serde_json::json!({ "plugins": { "Test": { "a": { "b": "x" } } } })
        );
    }

    #[test]
    fn an_import_that_cannot_be_saved_changes_nothing() {
        let _home = Home::new("settings");
        set("enableReactDevtools", false);
        fs::create_dir_all(dir().join("settings.json.tmp")).unwrap();

        let json = serde_json::json!({ "enableReactDevtools": true });
        assert!(import(&json, [("enableReactDevtools", Literal::Bool(false))]).is_err());
        assert!(!REACT_DEVTOOLS.get());
    }

    #[test]
    fn an_import_announces_only_the_settings_it_changes() {
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let _home = Home::new("settings");
        on_change(|key| {
            if key.starts_with("plugins.TestImport.") {
                CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
        let keys = || {
            [
                ("plugins.TestImport.kept", Literal::Text("")),
                ("plugins.TestImport.moved", Literal::Number(0.0)),
            ]
        };
        let first = serde_json::json!({ "plugins": { "TestImport": { "kept": "a", "moved": 1 } } });
        assert_eq!(import(&first, keys()).unwrap(), 2);
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::Relaxed), 2);
        let second = serde_json::json!({ "plugins": { "TestImport": { "kept": "a", "moved": 2 } } });
        assert_eq!(import(&second, keys()).unwrap(), 2);
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::Relaxed), 3);
        let saved = fs::metadata(dir().join("settings.json")).unwrap().modified().unwrap();
        assert_eq!(import(&second, keys()).unwrap(), 2);
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert_eq!(
            fs::metadata(dir().join("settings.json")).unwrap().modified().unwrap(),
            saved
        );
    }

    #[test]
    fn text_over_the_limit_is_not_a_setting_value() {
        let _home = Home::new("settings");
        let keys = || [("plugins.Test.note", Literal::Text(""))];
        let long = serde_json::json!({ "plugins": { "Test": { "note": "x".repeat(TEXT_LIMIT + 1) } } });
        assert_eq!(import(&long, keys()).unwrap(), 0);
        let fits = serde_json::json!({ "plugins": { "Test": { "note": "x".repeat(TEXT_LIMIT) } } });
        assert_eq!(import(&fits, keys()).unwrap(), 1);
    }

    #[test]
    fn toggle_persists_and_reloads() {
        let _home = Home::new("settings");

        assert!(QUICK_CSS.get());
        assert!(!toggle(&QUICK_CSS));
        assert!(!QUICK_CSS.get());

        // Re-parse from disk, independent of the cached store.
        assert_eq!(load()["useQuickCss"], false);
    }

    #[test]
    fn native_cfg_migrates_once_and_bad_json_is_kept() {
        let _home = Home::new("settings");
        fs::create_dir_all(dir()).unwrap();

        fs::write(dir().join("native.cfg"), "useQuickCss=0\nplugins.DevTools.enabled=1\n").unwrap();
        assert_eq!(load()["useQuickCss"], false);
        assert_eq!(load()["plugins.DevTools.enabled"], true);
        fs::write(dir().join("native.cfg"), "useQuickCss=1\n").unwrap();
        assert_eq!(load()["useQuickCss"], false);

        fs::write(dir().join("settings.json"), "{broken").unwrap();
        assert!(load().is_empty());
        assert_eq!(fs::read_to_string(dir().join("settings.json.bad")).unwrap(), "{broken");
        assert!(disk() == Disk::Replaceable);
        assert!(known().is_err());
        save("{}").unwrap();
        fs::write(dir().join("settings.json"), "{broken").unwrap();

        let utf16 = [0xFF, 0xFE, b'{', 0, b'}', 0];
        fs::write(dir().join("settings.json"), utf16).unwrap();
        assert!(load().is_empty());
        assert_eq!(fs::read(dir().join("settings.json.bad")).unwrap(), utf16);
        mark(Disk::Known);
    }

    #[cfg(windows)]
    #[test]
    fn a_settings_file_that_cannot_be_read_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let _home = Home::new("settings");
        fs::create_dir_all(dir()).unwrap();
        fs::write(dir().join("settings.json"), r#"{"keep":true}"#).unwrap();

        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir().join("settings.json"))
            .unwrap();
        assert!(load().is_empty());
        assert!(disk() == Disk::Kept);
        drop(held);
        assert!(save(r#"{"other":1}"#).is_err());
        assert_eq!(
            fs::read_to_string(dir().join("settings.json")).unwrap(),
            r#"{"keep":true}"#
        );

        assert!(known().is_err());

        mark(Disk::Known);
        SAVE_REFUSED.store(false, Ordering::Release);
        assert_eq!(known(), Ok(()));
        save(r#"{"other":1}"#).unwrap();
        assert_eq!(
            fs::read_to_string(dir().join("settings.json")).unwrap(),
            r#"{"other":1}"#
        );
    }

    #[test]
    fn storing_the_same_value_again_tells_nobody() {
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let _home = Home::new("settings");
        on_change(|key| {
            if key == "plugins.Test.same" {
                CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
        put("plugins.Test.same", Value::from("a"));
        put("plugins.Test.same", Value::from("a"));
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::Relaxed), 1);
        put("plugins.Test.same", Value::from("b"));
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[test]
    fn settings_reject_the_wrong_type() {
        let _home = Home::new("settings");
        let setting = Setting {
            key: "plugins.Test.mode",
            label: "Mode",
            description: "",
            default: Literal::Text("a"),
            choices: Choices::Options(&[
                Choice {
                    label: "A",
                    value: Literal::Text("a"),
                },
                Choice {
                    label: "One",
                    value: Literal::Number(1.0),
                },
            ]),
            restart_needed: false,
            hidden: false,
            requires: None,
            kind: Kind::Plain,
            placeholder: "",
            validated: false,
        };
        assert_eq!(setting.value(), "a");
        put(setting.key, Value::from(1));
        assert_eq!(setting.value(), 1);
        put(setting.key, Value::from("gone"));
        assert_eq!(setting.value(), "a");
    }

    #[test]
    fn each_kind_takes_only_its_own_shape_of_value() {
        static NONE: Value = Value::Null;
        static EMPTY: Value = Value::Array(Vec::new());
        let setting = |kind, default| Setting {
            key: "plugins.Test.kind",
            label: "",
            description: "",
            default,
            choices: Choices::Free,
            restart_needed: false,
            hidden: false,
            requires: None,
            kind,
            placeholder: "",
            validated: false,
        };
        let list = setting(Kind::List, Literal::Json(&EMPTY));
        assert!(list.accepts(&serde_json::json!(["a", "b"])));
        assert!(!list.accepts(&serde_json::json!(["a", 1])));
        let pairs = setting(Kind::KeyValue { value_placeholder: "" }, Literal::Json(&EMPTY));
        assert!(pairs.accepts(&serde_json::json!([["a", "b"]])));
        assert!(!pairs.accepts(&serde_json::json!([["a"]])));
        let big = setting(Kind::BigInt, Literal::Text("0"));
        assert!(big.accepts(&Value::from("-12345678901234567890")));
        assert!(!big.accepts(&Value::from("1e3")));
        let custom = setting(Kind::Custom, Literal::Json(&NONE));
        assert!(custom.accepts(&serde_json::json!({ "any": [1, "two"] })));
        let button = setting(
            Kind::Button {
                label: "Go",
                danger: false,
            },
            Literal::Json(&NONE),
        );
        assert!(!button.accepts(&Value::Null) && !button.stored() && custom.stored());
    }

    #[test]
    fn big_ints_colors_and_keybinds_are_read_in_one_form() {
        assert_eq!(big_int(" -0012 "), Some("-12".to_owned()));
        assert_eq!(big_int("-0"), Some("0".to_owned()));
        assert_eq!(
            [big_int(""), big_int("-"), big_int("1.0"), big_int(&"9".repeat(41))],
            [None, None, None, None]
        );
        assert!(hex_color("#5865F2") && hex_color("fff"));
        assert!(!hex_color("#ffff") && !hex_color("#ggg"));
        assert_eq!(keybind("K + Shift + Control"), Some("ctrl+shift+k".to_owned()));
        assert_eq!(keybind("cmd+alt+F5"), Some("alt+meta+f5".to_owned()));
        assert_eq!(
            [keybind("ctrl+shift"), keybind("a+b"), keybind("ctrl++")],
            [None, None, None]
        );
    }
}
