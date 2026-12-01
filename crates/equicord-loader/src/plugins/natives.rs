// Rust functions TS plugins can call through equicord.native.

use std::collections::BTreeMap;
use std::sync::RwLock;

use serde_json::Value;

type Native = fn(&Value) -> Result<Value, String>;

static NATIVES: RwLock<BTreeMap<&'static str, Native>> = RwLock::new(BTreeMap::new());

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
