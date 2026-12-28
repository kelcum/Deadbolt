// Cached Discord user settings populated from Gateway READY / USER_SETTINGS_UPDATE
// / USER_SETTINGS_PROTO_UPDATE, mirroring original Equicord's @api/UserSettings.

pub(super) mod proto;

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock, RwLock};

use serde_json::{Map, Value, json};

use crate::api::local_net::base64_encode;
use crate::bridge::b64_decode;

#[derive(Default)]
struct UserSettingsState {
    settings: Map<String, Value>,
    proto: Option<String>,
    folder_colors: OnceLock<BTreeMap<u64, u32>>,
}

static STATE: RwLock<Option<UserSettingsState>> = RwLock::new(None);

static PARKED: Mutex<BTreeMap<usize, UserSettingsState>> = Mutex::new(BTreeMap::new());

fn with_mut(f: impl FnOnce(&mut UserSettingsState)) {
    with_account(None, f);
}

fn with_account(account: Option<usize>, f: impl FnOnce(&mut UserSettingsState)) {
    if let Some(account) = account {
        if let Ok(mut parked) = PARKED.lock() {
            f(parked.entry(account).or_default());
        }
    } else if let Ok(mut guard) = STATE.write() {
        let state = guard.get_or_insert_with(UserSettingsState::default);
        state.folder_colors.take();
        f(state);
    }
}

pub fn switch_account(from: usize, to: usize) {
    if let (Ok(mut state), Ok(mut parked)) = (STATE.write(), PARKED.lock()) {
        let next = parked.remove(&to);
        if let Some(previous) = std::mem::replace(&mut *state, next) {
            parked.insert(from, previous);
        }
    }
}

fn cached_proto(user: &Value) -> Option<String> {
    let cache = crate::sqlite::Db::cache(user.as_str()?.parse().ok()?)?;
    let hex = cache
        .texts(
            c"SELECT hex(v) FROM user_settings_proto WHERE k='settings.preloaded'",
            &[],
        )?
        .pop()?;
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect();
    Some(base64_encode(&bytes?))
}

pub fn ingest(event: &str, data: &Value) {
    ingest_account(None, event, data);
}

pub fn ingest_account(account: Option<usize>, event: &str, data: &Value) {
    match event {
        "READY" => {
            let proto = data["user_settings_proto"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| cached_proto(&data["user"]["id"]));
            with_account(account, |s| {
                if let Some(obj) = data.get("user_settings").and_then(Value::as_object) {
                    s.settings = obj.clone();
                }
                if proto.is_some() {
                    s.proto = proto;
                }
            });
        }
        "USER_SETTINGS_UPDATE" => {
            if let Some(obj) = data.as_object() {
                with_account(account, |s| {
                    for (k, v) in obj {
                        s.settings.insert(k.clone(), v.clone());
                    }
                });
            }
        }
        "USER_SETTINGS_PROTO_UPDATE" => {
            let settings = data.get("settings").unwrap_or(data);
            if settings.get("type").and_then(Value::as_u64).is_some_and(|t| t != 1) {
                return;
            }
            if let Some(proto) = settings.get("proto").and_then(Value::as_str) {
                with_account(account, |s| {
                    let merged = data["partial"]
                        .as_bool()
                        .unwrap_or_default()
                        .then(|| proto::merge(&b64_decode(s.proto.as_deref().unwrap_or_default()), &b64_decode(proto)))
                        .flatten();
                    s.proto = Some(merged.map_or_else(|| proto.to_owned(), |bytes| base64_encode(&bytes)));
                });
            }
        }
        _ => {}
    }
}

pub fn apply_local_patch(patch: &Value) {
    if let Some(obj) = patch.as_object() {
        with_mut(|s| {
            for (k, v) in obj {
                s.settings.insert(k.clone(), v.clone());
            }
        });
    }
}

pub fn get(key: &str) -> Value {
    STATE
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|s| s.settings.get(key).cloned()))
        .unwrap_or(Value::Null)
}

pub fn get_all() -> Value {
    let map = STATE
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(|s| s.settings.clone()))
        .unwrap_or_default();
    Value::Object(map)
}

pub fn get_proto() -> Value {
    STATE
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|s| s.proto.clone()))
        .map(Value::String)
        .unwrap_or(Value::Null)
}

pub fn definitions() -> Value {
    Value::Array(proto::list())
}

pub(crate) fn folder_color(id: u64) -> Option<u32> {
    let guard = STATE.read().ok()?;
    let state = guard.as_ref()?;
    let colors = state.folder_colors.get_or_init(|| {
        let proto = state
            .proto
            .as_deref()
            .and_then(|data| proto::get(&b64_decode(data), "guildFolders", "folders"));
        let folders = proto
            .as_ref()
            .and_then(Value::as_array)
            .filter(|folders| !folders.is_empty())
            .or_else(|| state.settings.get("guild_folders")?.as_array());
        folders
            .into_iter()
            .flatten()
            .filter_map(|folder| {
                let id = folder["id"].get("value").unwrap_or(&folder["id"]);
                let id = id.as_u64().or_else(|| id.as_i64().map(|n| n as u64)).or_else(|| {
                    let raw = id.as_str()?;
                    raw.parse::<u64>()
                        .ok()
                        .or_else(|| raw.parse::<i64>().ok().map(|n| n as u64))
                })?;
                let color = folder["color"].get("value").unwrap_or(&folder["color"]);
                let rgb = color.as_u64().or_else(|| color.as_str()?.parse().ok())?;
                (id != 0 && rgb <= 0xffffff).then_some((id, rgb as u32))
            })
            .collect()
    });
    colors.get(&id).copied()
}

pub fn get_setting(group: &str, name: &str) -> Value {
    let proto = get_proto();
    proto::get(&b64_decode(proto.as_str().unwrap_or_default()), group, name).unwrap_or_default()
}

pub fn update_setting(group: &str, name: &str, value: &Value) -> Value {
    let mut result = json!({ "error": "User settings are not loaded yet" });
    with_mut(|s| {
        let Some(proto) = &s.proto else { return };
        let Some((next, patch)) = proto::set(&b64_decode(proto), group, name, value) else {
            result = json!({ "error": format!("Unknown user setting {group}.{name}") });
            return;
        };
        result = json!({ "settings": base64_encode(&patch) });
        s.proto = Some(base64_encode(&next));
    });
    result
}

#[cfg(test)]
pub fn reset() {
    if let Ok(mut guard) = STATE.write() {
        *guard = None;
    }
}
