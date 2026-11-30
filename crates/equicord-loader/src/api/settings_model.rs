// Native mirror of Equicord's boolean settings. Stored as key=0|1 lines at
// home()/settings/native.cfg, keyed by their path in Equicord's settings.json.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use serde_json::Value;

use crate::home;

pub struct Toggle {
    pub key: &'static str,
    pub label: &'static str,
    pub default: bool,
}

pub const ANALYTICS: Toggle = Toggle {
    key: "plugins.NoTrack.disableAnalytics", label: "Block Discord Analytics", default: true,
};

pub const CTRL_Q: Toggle = Toggle {
    key: "winCtrlQ", label: "Register Ctrl+Q to close Discord", default: false,
};

pub static TOGGLES: [Toggle; 5] = [
    Toggle { key: "useQuickCss", label: "Enable Custom CSS", default: true },
    ANALYTICS,
    Toggle { key: "autoUpdate", label: "Automatically update Equicord", default: true },
    Toggle { key: "enableReactDevtools", label: "Enable React Developer Tools", default: false },
    CTRL_Q,
];

static STORE: OnceLock<RwLock<BTreeMap<String, bool>>> = OnceLock::new();

fn dir() -> PathBuf {
    home().join("settings")
}

fn load() -> BTreeMap<String, bool> {
    let text = fs::read_to_string(dir().join("native.cfg")).unwrap_or_default();
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim() == "1"))
        .collect()
}

fn store() -> &'static RwLock<BTreeMap<String, bool>> {
    STORE.get_or_init(|| RwLock::new(load()))
}

fn save(values: &BTreeMap<String, bool>) {
    let d = dir();
    let _ = fs::create_dir_all(&d);
    let mut out = String::new();
    for (key, value) in values {
        out.push_str(key);
        out.push('=');
        out.push(if *value { '1' } else { '0' });
        out.push('\n');
    }
    let _ = fs::write(d.join("native.cfg"), out);
}

pub fn get(key: &str) -> bool {
    get_or(key, TOGGLES.iter().find(|t| t.key == key).is_some_and(|t| t.default))
}

pub fn get_or(key: &str, default: bool) -> bool {
    store().read().ok().and_then(|values| values.get(key).copied()).unwrap_or(default)
}

pub fn set(key: &str, value: bool) {
    if let Ok(mut values) = store().write() {
        values.insert(key.to_owned(), value);
        save(&values);
    }
}

// Accepts a backup ({"settings": ...}) or a raw Equicord settings.json. Keys are
// JSON paths, so only the given keys are read.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn import<K: AsRef<str>>(json: &Value, keys: impl IntoIterator<Item = K>) -> usize {
    let settings = json.get("settings").unwrap_or(json);
    let Ok(mut values) = store().write() else { return 0 };
    let mut count = 0;
    for key in keys {
        let key = key.as_ref();
        let found = key.split('.').try_fold(settings, |node, part| node.get(part));
        if let Some(found) = found.and_then(Value::as_bool) {
            values.insert(key.to_owned(), found);
            count += 1;
        }
    }
    save(&values);
    count
}

// No quickCss key, so desktop Equicord rejects the file instead of wiping its CSS.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn export<K: AsRef<str>>(keys: impl IntoIterator<Item = (K, bool)>) -> Value {
    let mut settings = Value::Null;
    for (key, default) in keys {
        let key = key.as_ref();
        let node = key.split('.').fold(&mut settings, |node, part| &mut node[part]);
        *node = Value::Bool(get_or(key, default));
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
mod tests {
    use super::*;

    // Both tests share the cached store and EQUICORD_HOME.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
        assert_eq!(import(&json, TOGGLES.iter().map(|t| t.key)), 2);
        assert!(get("enableReactDevtools"));
        assert!(!get(ANALYTICS.key));

        let exported = export(TOGGLES.iter().map(|t| (t.key, t.default)));
        assert_eq!(exported["settings"]["plugins"]["NoTrack"]["disableAnalytics"], false);
        assert!(exported.get("quickCss").is_none());
        assert_eq!(import(&exported, TOGGLES.iter().map(|t| t.key)), TOGGLES.len());
        assert!(load()["enableReactDevtools"]);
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

        let text = fs::read_to_string(tmp.join("settings").join("native.cfg")).unwrap();
        assert!(text.contains("useQuickCss=0"));

        // Re-parse from disk, independent of the cached store.
        assert!(!load()["useQuickCss"]);
        let _ = fs::remove_dir_all(&tmp);
    }
}
