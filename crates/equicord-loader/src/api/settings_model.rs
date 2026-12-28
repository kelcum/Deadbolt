// Native mirror of Equicord's settings. Stored flat in home()/settings/settings.json,
// keyed by their path in Equicord's settings.json.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::Duration;

use serde_json::Value;

use crate::home;
use crate::plugins::safe_mode;

// The longest text a setting holds. Every save rewrites the whole file and the
// settings UI copies each value on every render.
pub const TEXT_LIMIT: usize = 64 << 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Literal {
    Bool(bool),
    Number(f64),
    Text(&'static str),
    Custom(&'static str),
    Component(Option<&'static str>),
}

impl Literal {
    pub fn value(self) -> Value {
        match self {
            Literal::Bool(value) => Value::Bool(value),
            Literal::Number(value) => Value::from(value),
            Literal::Text(value) => Value::from(value),
            Literal::Custom(json) | Literal::Component(Some(json)) => serde_json::from_str(json).unwrap_or(Value::Null),
            Literal::Component(None) => Value::Null,
        }
    }

    pub fn accepts(self, value: &Value) -> bool {
        match self {
            Literal::Bool(_) => value.is_boolean(),
            Literal::Number(_) => value.is_number(),
            Literal::Text(_) => value.as_str().is_some_and(|text| text.len() <= TEXT_LIMIT),
            Literal::Custom(_) | Literal::Component(Some(_)) => value.to_string().len() <= TEXT_LIMIT,
            Literal::Component(None) => false,
        }
    }

    // 1 and 1.0 are different JSON values but the same setting.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn is(self, value: &Value) -> bool {
        match self {
            Literal::Number(number) => value.as_f64() == Some(number),
            Literal::Component(None) => false,
            _ => self.value() == *value,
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
    // Marks on a scale the user can only pick from. Any value of the default's type fits.
    Steps(&'static [Choice]),
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Choices {
    pub fn list(self) -> &'static [Choice] {
        match self {
            Choices::Free => &[],
            Choices::Options(list) | Choices::Marks(list) | Choices::Steps(list) => list,
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Setting {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub default: Literal,
    pub choices: Choices,
    pub restart_needed: bool,
    pub hidden: bool,
    pub requires: Option<&'static str>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Setting {
    pub fn value(&self) -> Value {
        value(self.key)
            .filter(|value| self.accepts(value))
            .unwrap_or_else(|| self.default.value())
    }

    pub fn accepts(&self, value: &Value) -> bool {
        match self.choices {
            Choices::Free | Choices::Marks(_) | Choices::Steps(_) => self.default.accepts(value),
            Choices::Options(list) => list.iter().any(|choice| choice.value.is(value)),
        }
    }
}

pub struct Toggle {
    pub key: &'static str,
    pub label: &'static str,
    pub default: bool,
}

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

pub static TOGGLES: [Toggle; 7] = [
    Toggle {
        key: "useQuickCss",
        label: "Enable Custom CSS",
        default: true,
    },
    Toggle {
        key: "themeOverlay",
        label: "Theme Game Overlay",
        default: false,
    },
    ANALYTICS,
    Toggle {
        key: "autoUpdate",
        label: "Automatically update Deadbolt",
        default: true,
    },
    Toggle {
        key: "autoUpdateNotification",
        label: "Get notified when an automatic update completes",
        default: true,
    },
    Toggle {
        key: "enableReactDevtools",
        label: "Enable React Developer Tools",
        default: false,
    },
    CTRL_Q,
];

// The settings outside plugins that are not switches in TOGGLES.
pub const CORE_KEYS: [(&str, Literal); 13] = [
    ("enabledThemes", Literal::Custom("[]")),
    ("themeLinks", Literal::Custom("[]")),
    ("enabledThemeLinks", Literal::Custom("[]")),
    ("themeNames", Literal::Custom("{}")),
    ("enableOnlineThemes", Literal::Bool(true)),
    ("pinnedThemes", Literal::Custom("[]")),
    ("themeActivationModes", Literal::Custom("{}")),
    ("plugins.favorites", Literal::Custom("[]")),
    ("notifications.logLimit", Literal::Number(50.0)),
    ("notifications.timeout", Literal::Number(5000.0)),
    ("notifications.position", Literal::Text("bottom-right")),
    ("notifications.useNative", Literal::Text("not-focused")),
    ("notifications.missed", Literal::Bool(true)),
];

pub const CLOUD_KEYS: [(&str, Literal); 3] = [
    ("cloud.url", Literal::Text("https://cloud.equicord.org/")),
    ("cloud.authenticated", Literal::Bool(false)),
    ("cloud.settingsSync", Literal::Bool(false)),
];

static STORE: OnceLock<RwLock<BTreeMap<String, Value>>> = OnceLock::new();
// What safe mode keeps off for this run, with the value each key has on disk.
static HELD: RwLock<BTreeMap<String, Value>> = RwLock::new(BTreeMap::new());
static LISTENERS: RwLock<Vec<fn(&str)>> = RwLock::new(Vec::new());
// Held by a writer from its change to the end of its file write, so files land
// in the order of the changes. Readers never take it.
static WRITER: Mutex<()> = Mutex::new(());
static DISK: Mutex<Disk> = Mutex::new(Disk::Known);
static SAVE_REFUSED: AtomicBool = AtomicBool::new(false);
static UNSAVED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

#[derive(Clone, Copy, PartialEq)]
enum Disk {
    Known,
    Replaceable,
    Kept,
}

fn disk() -> Disk {
    *DISK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn mark(disk: Disk) {
    *DISK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = disk;
}

fn dir() -> PathBuf {
    home().join("settings")
}

fn read_patiently(path: &Path) -> std::io::Result<Vec<u8>> {
    for _ in 0..10 {
        match fs::read(path) {
            Err(err) if err.kind() != ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(20)),
            read => return read,
        }
    }
    fs::read(path)
}

fn load() -> BTreeMap<String, Value> {
    match read_patiently(&dir().join("settings.json")) {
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
        save_logged(&values, values.keys().map(String::as_str));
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
    let d = dir();
    fs::create_dir_all(&d)?;
    let tmp = d.join("settings.json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, d.join("settings.json"))
}

pub(crate) fn hold_files(dir: &Path) -> Option<fs::File> {
    fs::create_dir_all(dir).ok()?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("write.lock"))
        .ok()?;
    for _ in 0..100 {
        if file.try_lock().is_ok() {
            return Some(file);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

fn save_changed<'a>(
    values: &BTreeMap<String, Value>,
    held: &BTreeMap<String, Value>,
    changed: impl IntoIterator<Item = &'a str>,
) -> std::io::Result<()> {
    let mut unsaved = UNSAVED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut keys = unsaved.clone();
    keys.extend(changed.into_iter().map(str::to_owned));
    let _held = hold_files(&dir());
    let on_disk = match fs::read(dir().join("settings.json")) {
        Ok(bytes) => serde_json::from_slice::<BTreeMap<String, Value>>(&bytes).ok(),
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let text = match on_disk {
        Some(mut merged) => {
            for key in keys {
                match held.get(&key).or_else(|| values.get(&key)) {
                    Some(value) => merged.insert(key, value.clone()),
                    None => merged.remove(&key),
                };
            }
            text_of(&merged)
        }
        None => {
            let mut values = values.clone();
            values.extend(held.clone());
            text_of(&values)
        }
    };
    save(&text)?;
    unsaved.clear();
    Ok(())
}

fn save_logged<'a>(values: &BTreeMap<String, Value>, changed: impl IntoIterator<Item = &'a str> + Clone) {
    if let Err(err) = save_changed(values, &held(), changed.clone()) {
        UNSAVED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend(changed.into_iter().map(str::to_owned));
        if disk() == Disk::Kept && SAVE_REFUSED.swap(true, Ordering::AcqRel) {
            return;
        }
        crate::log(&format!("settings: settings.json could not be saved: {err}"));
    }
}

pub fn known() -> Result<(), &'static str> {
    store();
    match disk() {
        Disk::Known => Ok(()),
        Disk::Replaceable | Disk::Kept => Err(
            "settings.json could not be read when Discord started, so nothing was sent or exported. Restart Discord and try again.",
        ),
    }
}

pub fn get(key: &str) -> bool {
    get_or(key, TOGGLES.iter().find(|t| t.key == key).is_some_and(|t| t.default))
}

pub fn get_or(key: &str, default: bool) -> bool {
    store()
        .read()
        .ok()
        .and_then(|values| values.get(key).and_then(Value::as_bool))
        .unwrap_or(default)
}

fn held() -> std::sync::RwLockReadGuard<'static, BTreeMap<String, Value>> {
    HELD.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn let_go(key: &str) {
    HELD.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(key);
}

pub fn hold_plugins() {
    let _writer = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Ok(mut values) = store().write() else { return };
    let mut held = HELD.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    for (key, value) in values.iter_mut() {
        if *value == true && safe_mode::plugin_of(key).is_some_and(safe_mode::holds) {
            held.insert(key.clone(), std::mem::replace(value, Value::Bool(false)));
        }
    }
}

pub fn keep_off(name: &str) -> Result<(), String> {
    let key = format!("plugins.{name}.enabled");
    let _writer = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut held = held().clone();
    held.insert(key.clone(), Value::Bool(false));
    with_read(|values| save_changed(values, &held, [key.as_str()])).map_err(|err| err.to_string())?;
    *HELD.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = held;
    Ok(())
}

pub fn saved(key: &str) -> Option<Value> {
    let held = held().get(key).cloned();
    held.or_else(|| value(key))
}

pub fn saved_plugins() -> Vec<(String, bool)> {
    let keys: Vec<String> = with_read(|values| values.keys().chain(held().keys()).cloned().collect());
    keys.iter()
        .filter_map(|key| Some((safe_mode::plugin_of(key)?.to_owned(), saved(key)?.as_bool()?)))
        .collect()
}

pub fn value(key: &str) -> Option<Value> {
    store().read().ok().and_then(|values| values.get(key).cloned())
}

/// Read multiple settings under a single shared lock (avoids lock/allocation churn on UI render loops).
pub fn with_read<R>(f: impl FnOnce(&BTreeMap<String, Value>) -> R) -> R {
    let guard = store().read().unwrap_or_else(|e| e.into_inner());
    f(&guard)
}

pub fn set(key: &str, value: bool) {
    put(key, Value::Bool(value));
}

// Storing the value a key already has does nothing, so a change handler that
// writes its own setting back comes to rest.
pub fn put(key: &str, value: Value) {
    update(key, |_| Some(value));
}

pub(super) fn update(key: &str, change: impl FnOnce(Option<&Value>) -> Option<Value>) {
    let writer = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Ok(mut values) = store().write() else { return };
    let Some(value) = change(values.get(key)) else { return };
    if values.get(key) == Some(&value) {
        return;
    }
    values.insert(key.to_owned(), value);
    drop(values);
    let_go(key);
    with_read(|values| save_logged(values, [key]));
    drop(writer);
    notify(key);
}

pub fn remove(key: &str) {
    let writer = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Ok(mut values) = store().write() else { return };
    if values.remove(key).is_none() {
        return;
    }
    drop(values);
    let_go(key);
    with_read(|values| save_logged(values, [key]));
    drop(writer);
    notify(key);
}

// Like a write to Equicord's PlainSettings, saved without telling any listener. None removes the key.
pub fn write_quiet(key: &str, value: Option<Value>) {
    let _writer = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Ok(mut values) = store().write() else { return };
    if values.get(key) == value.as_ref() {
        return;
    }
    match value {
        Some(value) => values.insert(key.to_owned(), value),
        None => values.remove(key),
    };
    drop(values);
    let_go(key);
    with_read(|values| save_logged(values, [key]));
}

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

// Equicord's isSafeObject.
fn is_safe(value: &Value) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .all(|(key, value)| !matches!(key.as_str(), "__proto__" | "constructor" | "prototype") && is_safe(value)),
        Value::Array(items) => items.iter().all(is_safe),
        _ => true,
    }
}

// Accepts a backup ({"settings": ...}) or a raw Equicord settings.json. Keys are
// JSON paths, so only the given keys are read. The store takes the values only
// once they are on disk, a failed write leaves it as it was. Returns how many
// settings the file holds. Only the ones whose value changes are saved and announced.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn import<K: AsRef<str>>(json: &Value, keys: impl IntoIterator<Item = (K, Literal)>) -> std::io::Result<usize> {
    if !is_safe(json) {
        return Err(std::io::Error::other("Unsafe Settings"));
    }
    let settings = json.get("settings").unwrap_or(json);
    let keys: Vec<(K, Literal)> = keys.into_iter().collect();
    let mut changed = Vec::new();
    let mut fitting = 0;
    let writer = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut values = store()
        .read()
        .map_err(|_| std::io::Error::other("the settings store is unusable"))?
        .clone();
    let mut held = held().clone();
    // Any type and size is taken, readers fall back to their default.
    for (key, _) in keys {
        let Some(found) = key.as_ref().split('.').try_fold(settings, |node, part| node.get(part)) else {
            continue;
        };
        fitting += 1;
        let name = key.as_ref();
        if held.get(name).or_else(|| values.get(name)) != Some(found) {
            if safe_mode::plugin_of(name).is_some_and(safe_mode::holds) {
                held.insert(name.to_owned(), found.clone());
                values.insert(name.to_owned(), Value::Bool(false));
            } else {
                values.insert(name.to_owned(), found.clone());
            }
            changed.push(key);
        }
    }
    if changed.is_empty() {
        return Ok(fitting);
    }
    save_changed(&values, &held, changed.iter().map(AsRef::as_ref))?;
    if let Ok(mut stored) = store().write() {
        *stored = values;
        *HELD.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = held;
    }
    drop(writer);
    for key in &changed {
        notify(key.as_ref());
    }
    Ok(fitting)
}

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
            Some(node) => *node = saved(key).unwrap_or_else(|| default.value()),
        }
    }
    serde_json::json!({ "settings": settings })
}

#[allow(dead_code)]
pub fn toggle(key: &str) -> bool {
    let default = TOGGLES.iter().find(|t| t.key == key).is_some_and(|t| t.default);
    let writer = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Ok(mut values) = store().write() else {
        return !default;
    };
    let current = values.get(key).and_then(Value::as_bool).unwrap_or(default);
    let now = !current;
    values.insert(key.to_owned(), Value::Bool(now));
    drop(values);
    let_go(key);
    with_read(|values| save_logged(values, [key]));
    drop(writer);
    notify(key);
    now
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Every test that uses the settings store shares the cached store and EQUICORD_HOME.
    pub(crate) static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(crate) fn release_held() {
        HELD.write().unwrap_or_else(|poisoned| poisoned.into_inner()).clear();
    }

    pub(crate) struct Home {
        path: PathBuf,
        previous: Option<std::ffi::OsString>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Home {
        pub(crate) fn new(tag: &str) -> Home {
            let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            static HOMES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let home = HOMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("eq-{tag}-test-{}-{home}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            let previous = std::env::var_os("EQUICORD_HOME");
            // SAFETY: the test holds LOCK, so no other test uses the variable.
            unsafe { std::env::set_var("EQUICORD_HOME", &path) };
            Home {
                path,
                previous,
                _lock: lock,
            }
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
            // SAFETY: the test holds LOCK, so no other test uses the variable.
            unsafe {
                match self.previous.take() {
                    Some(previous) => std::env::set_var("EQUICORD_HOME", previous),
                    None => std::env::remove_var("EQUICORD_HOME"),
                }
            }
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn import_reads_equicord_paths_and_export_round_trips() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };

        let json = serde_json::json!({
            "enableReactDevtools": true,
            "themeLinks": [],
            "plugins": { "NoTrack": { "enabled": true, "disableAnalytics": false } },
        });
        let keys = || TOGGLES.iter().map(|t| (t.key, Literal::Bool(t.default)));
        assert_eq!(import(&json, keys()).unwrap(), 2);
        assert!(get("enableReactDevtools"));
        assert!(!get(ANALYTICS.key));

        let exported = export(keys());
        assert_eq!(exported["settings"]["plugins"]["NoTrack"]["disableAnalytics"], false);
        assert!(exported.get("quickCss").is_none());
        assert_eq!(import(&exported, keys()).unwrap(), TOGGLES.len());
        assert_eq!(load()["enableReactDevtools"], true);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn export_leaves_out_a_key_that_collides_with_another() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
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
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_import_that_cannot_be_saved_changes_nothing() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
        let _ = fs::remove_dir_all(&tmp);
        set("enableReactDevtools", false);
        fs::create_dir_all(dir().join("settings.json.tmp")).unwrap();

        let json = serde_json::json!({ "enableReactDevtools": true });
        assert!(import(&json, [("enableReactDevtools", Literal::Bool(false))]).is_err());
        assert!(!get("enableReactDevtools"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_import_announces_only_the_settings_it_changes() {
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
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
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_import_keeps_a_long_value_and_refuses_unsafe_keys() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
        let keys = || [("plugins.Test.note", Literal::Text(""))];
        let long = serde_json::json!({ "plugins": { "Test": { "note": "x".repeat(TEXT_LIMIT + 1) } } });
        assert_eq!(import(&long, keys()).unwrap(), 1);
        for name in ["__proto__", "constructor", "prototype"] {
            let unsafe_json = serde_json::json!({ "plugins": { "Test": { "note": [{ name: 1 }] } } });
            assert!(import(&unsafe_json, keys()).is_err(), "{name}");
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_save_keeps_what_another_discord_wrote_meanwhile() {
        let home = Home::new("two-discords");
        put("plugins.TestShared.mine", Value::from(1));
        put("plugins.TestShared.gone", Value::from(1));
        let file = home.join("settings").join("settings.json");
        let mut other: BTreeMap<String, Value> = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        other.insert("plugins.TestShared.theirs".to_owned(), Value::from(2));
        fs::write(&file, text_of(&other)).unwrap();

        put("plugins.TestShared.mine", Value::from(3));
        remove("plugins.TestShared.gone");

        let saved = load();
        assert_eq!(saved["plugins.TestShared.mine"], 3);
        assert_eq!(saved["plugins.TestShared.theirs"], 2);
        assert!(!saved.contains_key("plugins.TestShared.gone"));
    }

    #[test]
    fn only_one_writer_holds_the_files() {
        let home = Home::new("held-files");
        let held = hold_files(&home).unwrap();
        assert!(hold_files(&home).is_none());
        drop(held);
        assert!(hold_files(&home).is_some());
    }

    #[test]
    fn a_change_that_could_not_be_saved_goes_out_with_the_next_one() {
        let home = Home::new("late-save");
        put("plugins.TestLate.first", Value::from(1));
        let blocked = home.join("settings").join("settings.json.tmp");
        fs::create_dir_all(&blocked).unwrap();
        put("plugins.TestLate.first", Value::from(2));
        assert_eq!(load()["plugins.TestLate.first"], 1);
        fs::remove_dir(&blocked).unwrap();
        put("plugins.TestLate.second", Value::from(1));
        assert_eq!(load()["plugins.TestLate.first"], 2);
    }

    #[test]
    fn toggle_persists_and_reloads() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
        let _ = fs::remove_dir_all(&tmp);

        assert!(get("useQuickCss"));
        assert!(!toggle("useQuickCss"));
        assert!(!get("useQuickCss"));

        // Re-parse from disk, independent of the cached store.
        assert_eq!(load()["useQuickCss"], false);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn native_cfg_migrates_once_and_bad_json_is_kept() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
        let _ = fs::remove_dir_all(&tmp);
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
        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(windows)]
    #[test]
    fn a_settings_file_that_cannot_be_read_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
        let _ = fs::remove_dir_all(&tmp);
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
        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(windows)]
    #[test]
    fn a_settings_file_that_is_locked_for_a_moment_is_still_read() {
        use std::os::windows::fs::OpenOptionsExt;
        let home = Home::new("briefly-locked");
        let file = home.join("settings").join("settings.json");
        fs::create_dir_all(dir()).unwrap();
        fs::write(&file, r#"{"keep":true}"#).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(held);
        });
        let loaded = load();
        release.join().unwrap();
        let state = disk();
        mark(Disk::Known);
        assert_eq!(loaded.get("keep"), Some(&Value::Bool(true)));
        assert!(state == Disk::Known);
    }

    #[test]
    fn storing_the_same_value_again_tells_nobody() {
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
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
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn settings_reject_the_wrong_type() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &tmp) };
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
        };
        assert_eq!(setting.value(), "a");
        put(setting.key, Value::from(1));
        assert_eq!(setting.value(), 1);
        put(setting.key, Value::from("gone"));
        assert_eq!(setting.value(), "a");
        let _ = fs::remove_dir_all(&tmp);
    }
}
