// Native mirror of Equicord's settings. Stored flat in home()/settings/settings.json,
// keyed by their path in Equicord's settings.json.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use serde_json::Value;

use crate::home;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Literal {
    Bool(bool),
    Number(f64),
    Text(&'static str),
}

impl Literal {
    pub fn value(self) -> Value {
        match self {
            Literal::Bool(value) => Value::Bool(value),
            Literal::Number(value) => Value::from(value),
            Literal::Text(value) => Value::from(value),
        }
    }

    fn accepts(self, value: &Value) -> bool {
        match self {
            Literal::Bool(_) => value.is_boolean(),
            Literal::Number(_) => value.is_number(),
            Literal::Text(_) => value.is_string(),
        }
    }

    // 1 and 1.0 are different JSON values but the same setting.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn is(self, value: &Value) -> bool {
        match self {
            Literal::Number(number) => value.as_f64() == Some(number),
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

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Setting {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub default: Literal,
    pub choices: &'static [Choice],
    pub restart_needed: bool,
    pub hidden: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Setting {
    pub fn value(&self) -> Value {
        value(self.key)
            .filter(|value| self.accepts(value))
            .unwrap_or_else(|| self.default.value())
    }

    pub fn accepts(&self, value: &Value) -> bool {
        if self.choices.is_empty() {
            return self.default.accepts(value);
        }
        self.choices.iter().any(|choice| choice.value.is(value))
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

pub static TOGGLES: [Toggle; 5] = [
    Toggle {
        key: "useQuickCss",
        label: "Enable Custom CSS",
        default: true,
    },
    ANALYTICS,
    Toggle {
        key: "autoUpdate",
        label: "Automatically update Equicord",
        default: true,
    },
    Toggle {
        key: "enableReactDevtools",
        label: "Enable React Developer Tools",
        default: false,
    },
    CTRL_Q,
];

static STORE: OnceLock<RwLock<BTreeMap<String, Value>>> = OnceLock::new();
static LISTENERS: RwLock<Vec<fn(&str)>> = RwLock::new(Vec::new());

fn dir() -> PathBuf {
    home().join("settings")
}

fn load() -> BTreeMap<String, Value> {
    match fs::read_to_string(dir().join("settings.json")) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(values) => return values,
            Err(err) => {
                // The next save replaces the unreadable file.
                let _ = fs::copy(dir().join("settings.json"), dir().join("settings.json.bad"));
                crate::log(&format!("settings: settings.json could not be read: {err}"));
                return BTreeMap::new();
            }
        },
        Err(err) if err.kind() != ErrorKind::NotFound => {
            crate::log(&format!("settings: settings.json could not be read: {err}"));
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
        save(&values);
    }
    values
}

fn store() -> &'static RwLock<BTreeMap<String, Value>> {
    STORE.get_or_init(|| RwLock::new(load()))
}

fn save(values: &BTreeMap<String, Value>) {
    let d = dir();
    let _ = fs::create_dir_all(&d);
    let text = serde_json::to_string_pretty(values).unwrap_or_default();
    let tmp = d.join("settings.json.tmp");
    if let Err(err) = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, d.join("settings.json"))) {
        crate::log(&format!("settings: settings.json could not be saved: {err}"));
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

pub fn value(key: &str) -> Option<Value> {
    store().read().ok().and_then(|values| values.get(key).cloned())
}

pub fn set(key: &str, value: bool) {
    put(key, Value::Bool(value));
}

pub fn put(key: &str, value: Value) {
    if let Ok(mut values) = store().write() {
        values.insert(key.to_owned(), value);
        save(&values);
    }
    notify(key);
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

// Accepts a backup ({"settings": ...}) or a raw Equicord settings.json. Keys are
// JSON paths, so only the given keys are read.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn import<K: AsRef<str>>(json: &Value, keys: impl IntoIterator<Item = (K, Literal)>) -> usize {
    let settings = json.get("settings").unwrap_or(json);
    let mut changed = Vec::new();
    if let Ok(mut values) = store().write() {
        for (key, default) in keys {
            let found = key.as_ref().split('.').try_fold(settings, |node, part| node.get(part));
            if let Some(found) = found.filter(|found| default.accepts(found)) {
                values.insert(key.as_ref().to_owned(), found.clone());
                changed.push(key);
            }
        }
        save(&values);
    }
    for key in &changed {
        notify(key.as_ref());
    }
    changed.len()
}

// No quickCss key, so desktop Equicord rejects the file instead of wiping its CSS.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn export<K: AsRef<str>>(keys: impl IntoIterator<Item = (K, Literal)>) -> Value {
    let mut settings = Value::Null;
    for (key, default) in keys {
        let key = key.as_ref();
        let node = key.split('.').fold(&mut settings, |node, part| &mut node[part]);
        *node = value(key).unwrap_or_else(|| default.value());
    }
    serde_json::json!({ "settings": settings })
}

#[allow(dead_code)]
pub fn toggle(key: &str) -> bool {
    let now = !get(key);
    set(key, now);
    now
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Every test that uses the settings store shares the cached store and EQUICORD_HOME.
    pub(crate) static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn import_reads_equicord_paths_and_export_round_trips() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);

        let json = serde_json::json!({
            "enableReactDevtools": true,
            "themeLinks": [],
            "plugins": { "NoTrack": { "enabled": true, "disableAnalytics": false } },
        });
        let keys = || TOGGLES.iter().map(|t| (t.key, Literal::Bool(t.default)));
        assert_eq!(import(&json, keys()), 2);
        assert!(get("enableReactDevtools"));
        assert!(!get(ANALYTICS.key));

        let exported = export(keys());
        assert_eq!(exported["settings"]["plugins"]["NoTrack"]["disableAnalytics"], false);
        assert!(exported.get("quickCss").is_none());
        assert_eq!(import(&exported, keys()), TOGGLES.len());
        assert_eq!(load()["enableReactDevtools"], true);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn toggle_persists_and_reloads() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);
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
        std::env::set_var("EQUICORD_HOME", &tmp);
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
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn settings_reject_the_wrong_type() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);
        let setting = Setting {
            key: "plugins.Test.mode",
            label: "Mode",
            description: "",
            default: Literal::Text("a"),
            choices: &[
                Choice {
                    label: "A",
                    value: Literal::Text("a"),
                },
                Choice {
                    label: "One",
                    value: Literal::Number(1.0),
                },
            ],
            restart_needed: false,
            hidden: false,
        };
        assert_eq!(setting.value(), "a");
        put(setting.key, Value::from(1));
        assert_eq!(setting.value(), 1);
        put(setting.key, Value::from("gone"));
        assert_eq!(setting.value(), "a");
        let _ = fs::remove_dir_all(&tmp);
    }
}
