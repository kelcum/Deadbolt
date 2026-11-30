// Native mirror of Equicord's boolean top-level settings. Stored as key=0|1 lines
// at home()/settings/native.cfg, keeping Equicord's key names for a later import.

use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use crate::home;

pub struct Toggle {
    pub key: &'static str,
    pub label: &'static str,
    pub default: bool,
}

pub const ANALYTICS: Toggle = Toggle {
    key: "disableAnalytics", label: "Block Discord Analytics", default: true,
};

pub static TOGGLES: [Toggle; 6] = [
    Toggle { key: "useQuickCss", label: "Enable Custom CSS", default: true },
    ANALYTICS,
    Toggle { key: "autoUpdate", label: "Automatically update Equicord", default: true },
    Toggle { key: "enableReactDevtools", label: "Enable React Developer Tools", default: false },
    Toggle { key: "winCtrlQ", label: "Register Ctrl+Q to close Discord", default: false },
    Toggle { key: "patchBuildExpiry", label: "Disable Discord build expiry", default: true },
];

static STORE: OnceLock<RwLock<Vec<bool>>> = OnceLock::new();

fn dir() -> PathBuf {
    home().join("settings")
}

fn load() -> Vec<bool> {
    let mut vals: Vec<bool> = TOGGLES.iter().map(|t| t.default).collect();
    if let Ok(text) = fs::read_to_string(dir().join("native.cfg")) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                if let Some(i) = TOGGLES.iter().position(|t| t.key == k.trim()) {
                    vals[i] = v.trim() == "1";
                }
            }
        }
    }
    vals
}

fn store() -> &'static RwLock<Vec<bool>> {
    STORE.get_or_init(|| RwLock::new(load()))
}

fn save(vals: &[bool]) {
    let d = dir();
    let _ = fs::create_dir_all(&d);
    let mut out = String::new();
    for (t, v) in TOGGLES.iter().zip(vals) {
        out.push_str(t.key);
        out.push('=');
        out.push(if *v { '1' } else { '0' });
        out.push('\n');
    }
    let _ = fs::write(d.join("native.cfg"), out);
}

pub fn get(key: &str) -> bool {
    match TOGGLES.iter().position(|t| t.key == key) {
        Some(i) => store().read().map_or(TOGGLES[i].default, |v| v[i]),
        None => false,
    }
}

pub fn set(key: &str, value: bool) {
    let Some(index) = TOGGLES.iter().position(|t| t.key == key) else { return };
    if let Ok(mut values) = store().write() {
        values[index] = value;
        save(&values);
    }
}

#[allow(dead_code)]
pub fn toggle(key: &str) -> bool {
    let i = match TOGGLES.iter().position(|t| t.key == key) {
        Some(i) => i,
        None => return false,
    };
    let Ok(mut guard) = store().write() else { return get(key) };
    guard[i] = !guard[i];
    let now = guard[i];
    save(&guard);
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_persists_and_reloads() {
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);
        let _ = fs::remove_dir_all(&tmp);

        assert!(get("useQuickCss"));
        assert!(!toggle("useQuickCss"));
        assert!(!get("useQuickCss"));

        let text = fs::read_to_string(tmp.join("settings").join("native.cfg")).unwrap();
        assert!(text.contains("useQuickCss=0"));

        // Re-parse from disk, independent of the cached store.
        let reloaded = load();
        assert!(!reloaded[0]);
        let _ = fs::remove_dir_all(&tmp);
    }
}
