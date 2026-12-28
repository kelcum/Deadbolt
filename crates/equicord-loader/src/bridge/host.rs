use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use super::{Task, b64_decode, b64_encode};
use crate::api::{gateway, rest, settings_model};
use crate::plugin_api::{audio_player, message_accessories, settings as settings_api};
use crate::{home, log, plugins};

static UPLOAD_CHUNKS: Mutex<BTreeMap<(String, u32), Vec<u8>>> = Mutex::new(BTreeMap::new());
const UPLOAD_CHUNK: u64 = 4 << 20;
const MOST_AUDIO_OPS: usize = 4096;

pub(super) struct MessageReply(pub Option<Task>);

impl Drop for MessageReply {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            super::send(task);
        }
    }
}

#[derive(Default)]
pub(super) struct Shared {
    pub message_replies: Mutex<Option<std::sync::mpsc::Sender<MessageReply>>>,
    pub owner: gateway::Owner,
    next_timer: AtomicU32,
    next_request: AtomicU32,
    pub timers: Mutex<BTreeMap<(Instant, u32), String>>,
    #[allow(clippy::type_complexity)]
    pub subscriptions: Mutex<HashMap<(String, String), (u64, Vec<String>)>>,
    pub settings: Mutex<HashMap<String, Value>>,
    pub audio: Mutex<VecDeque<(String, u32, audio_player::Op)>>,
    pub running: Mutex<HashSet<String>>,
    pub scripted: Mutex<HashSet<String>>,
    storage: Mutex<HashMap<String, StorageRead>>,
}

#[derive(Default)]
struct StorageRead {
    stamp: Option<(SystemTime, u64)>,
    failed: bool,
}

#[cfg(not(feature = "quickjs"))]
pub(super) const METHODS: &[&str] = &[
    "host.audioNames",
    "host.audioOp",
    "host.audioType",
    "host.badgeOp",
    "host.callNative",
    "host.clearTimer",
    "host.cloudRequest",
    "host.dataStoreOp",
    "host.defineSettings",
    "host.dispatchLocal",
    "host.extensionOp",
    "host.fetch",
    "host.frecencyOp",
    "host.gatewayOpName",
    "host.generateId",
    "host.getSetting",
    "host.getUser",
    "host.iconNames",
    "host.image",
    "host.listCommands",
    "host.localSocketOp",
    "host.log",
    "host.memberDecoratorOp",
    "host.modalOp",
    "host.natives",
    "host.noticeOp",
    "host.notificationOp",
    "host.overlay",
    "host.pickFile",
    "host.pickFiles",
    "host.pluginInfo",
    "host.publishSurfaceProps",
    "host.readStorage",
    "host.readUpload",
    "host.registerCommand",
    "host.removeSurfaceProvider",
    "host.request",
    "host.requestId",
    "host.requestSurfaceRefresh",
    "host.restartTimer",
    "host.saveBytes",
    "host.saveFile",
    "host.sendBotMessage",
    "host.sendGateway",
    "host.setSetting",
    "host.setTimer",
    "host.settingsOp",
    "host.settingsTab",
    "host.soundpackMap",
    "host.soundpacks",
    "host.storeQuery",
    "host.styleOp",
    "host.subscribe",
    "host.surfaceClassesAvailable",
    "host.surfaceData",
    "host.syncOp",
    "host.takeCommandArgs",
    "host.takeUploadChunk",
    "host.unregisterCommand",
    "host.unsubscribe",
    "host.updateMessage",
    "host.userSettingsOp",
    "host.writeStorage",
    "host.zip",
];

// Sensitive calls require explicit grants for user/dev plugins; built-in plugins get them by default.
#[cfg(not(feature = "quickjs"))]
const SENSITIVE: &[&str] = &[
    "host.request",
    "host.fetch",
    "host.cloudRequest",
    "host.sendGateway",
    "host.pickFile",
    "host.pickFiles",
    "host.saveFile",
    "host.saveBytes",
    "host.readUpload",
    "host.takeUploadChunk",
    "host.localSocketOp",
    "host.callNative",
];

#[cfg(not(feature = "quickjs"))]
pub(super) fn grants_for(owner: &str, userplugin: bool) -> Vec<&'static str> {
    settings_model::with_read(|all| {
        let allow_all = all.get(&format!("stardust.grants.{owner}.*")).and_then(Value::as_bool);
        METHODS
            .iter()
            .copied()
            .filter(|method| {
                let default = if userplugin {
                    allow_all.unwrap_or(!SENSITIVE.contains(method))
                } else {
                    allow_all.unwrap_or(true)
                };
                all.get(&format!("stardust.grants.{owner}.{method}"))
                    .and_then(Value::as_bool)
                    .unwrap_or(default)
            })
            .collect()
    })
}

fn fits_pending(def: &Value, value: &Value) -> bool {
    if def["component"] == true {
        return !def["default"].is_null() && value.to_string().len() <= settings_model::TEXT_LIMIT;
    }
    if def["custom"] == true {
        return value.to_string().len() <= settings_model::TEXT_LIMIT;
    }
    let choices = def["choices"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if !choices.is_empty() && def["marks"] != true {
        return choices.iter().any(|choice| {
            let expected = &choice["value"];
            match (expected.as_f64(), value.as_f64()) {
                (Some(a), Some(b)) => a == b,
                _ => expected == value,
            }
        });
    }
    match (&def["default"], value) {
        (Value::Bool(_), Value::Bool(_)) => true,
        (Value::Number(_), Value::Number(_)) => true,
        (Value::String(_), Value::String(text)) => text.len() <= settings_model::TEXT_LIMIT,
        _ => false,
    }
}

pub(super) fn fits(shared: &Shared, owner: &str, full_key: &str, raw_key: &str, value: &Value) -> bool {
    let declared = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == owner)
        .and_then(|plugin| plugin.settings.iter().find(|setting| setting.key == full_key));
    if let Some(setting) = declared {
        return setting.accepts(value);
    }
    if let Some(pending) = shared
        .settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(owner)
        .and_then(Value::as_array)
        .and_then(|defs| defs.iter().find(|def| def["key"].as_str() == Some(raw_key)))
    {
        return fits_pending(pending, value);
    }
    match value {
        Value::Bool(_) | Value::Number(_) => true,
        Value::String(text) => text.len() <= settings_model::TEXT_LIMIT,
        Value::Array(_) | Value::Object(_) => value.to_string().len() <= settings_model::TEXT_LIMIT,
        Value::Null => false,
    }
}

fn storage_path(name: &str) -> PathBuf {
    home().join("plugins-data").join(format!("{name}.json"))
}

pub(super) fn surface_classes_available(surface: Option<String>) -> bool {
    crate::plugin_api::surface_classes::available(surface)
}

pub(super) fn surface_data(surface: &str) -> String {
    serde_json::to_string(&crate::plugin_api::surface_classes::data(surface)).unwrap_or_default()
}

pub(super) fn publish_surface_props(owner: &str, surface: &str, provider: u32, json: &str) -> Option<String> {
    crate::plugin_api::surface_classes::publish(owner, surface, provider, json).err()
}

pub(super) fn remove_surface_provider(owner: &str, surface: &str, provider: u32) {
    crate::plugin_api::surface_classes::remove(owner, surface, provider);
}

pub(super) fn request_surface_refresh(owner: &str, surface: String) {
    if !super::send(Task::RefreshSurface {
        owner: owner.to_owned(),
        surface,
    }) {
        crate::plugin_api::surface_classes::redraw();
    }
}

pub(super) fn log_message(owner: &str, level: &str, message: &str) {
    log(&format!(
        "{owner}: {}{message}",
        if level == "info" {
            String::new()
        } else {
            format!("{level}: ")
        }
    ));
}

pub(super) fn get_setting(shared: &Shared, owner: &str, key: &str) -> Option<String> {
    let full_key = format!("plugins.{owner}.{key}");
    settings_model::value(&full_key)
        .filter(|value| fits(shared, owner, &full_key, key, value))
        .map(|value| value.to_string())
}

pub(super) fn set_setting(shared: &Shared, owner: &str, key: &str, json: &str, quiet: bool) -> bool {
    let Ok(value) = serde_json::from_str(json) else {
        return false;
    };
    let full_key = format!("plugins.{owner}.{key}");
    if !fits(shared, owner, &full_key, key, &value) {
        return false;
    }
    match quiet {
        true => settings_model::write_quiet(&full_key, Some(value)),
        false => settings_model::put(&full_key, value),
    }
    true
}

pub(super) fn define_settings(shared: &Shared, owner: &str, json: &str) {
    let defined = serde_json::from_str(json).unwrap_or_default();
    shared
        .settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(owner.to_owned(), defined);
}

pub(super) fn subscribe(shared: &Shared, owner: &str, kind: &str, event: &str) {
    let mut subscriptions = shared.subscriptions.lock().unwrap_or_else(|e| e.into_inner());
    let entry = subscriptions
        .entry((kind.to_owned(), event.to_owned()))
        .or_insert_with(|| {
            let id = if kind == "before" {
                gateway::before(shared.owner, event, super::ask)
            } else {
                gateway::after(shared.owner, event, |event, data| {
                    super::send_after(event, data);
                })
            };
            (id, Vec::new())
        });
    entry.1.push(owner.to_owned());
}

pub(super) fn unsubscribe(shared: &Shared, name: &str, kind: &str, event: &str) {
    let key = (kind.to_owned(), event.to_owned());
    let mut subscriptions = shared.subscriptions.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, names)) = subscriptions.get_mut(&key) {
        names.retain(|other| other != name);
        if names.is_empty() {
            gateway::remove(*id);
            subscriptions.remove(&key);
        }
    }
}

fn add_timer(shared: &Shared, name: &str, id: u32, wait: f64) {
    let wait = Duration::from_millis(wait.clamp(0.0, 1e10) as u64);
    shared
        .timers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((Instant::now() + wait, id), name.to_owned());
}

pub(super) fn set_timer(shared: &Shared, owner: &str, wait: f64) -> u32 {
    let id = shared
        .next_timer
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.wrapping_add(1).max(1)))
        .map_or(1, |n| n.wrapping_add(1).max(1));
    add_timer(shared, owner, id, wait);
    id
}

pub(super) fn restart_timer(shared: &Shared, owner: &str, id: u32, wait: f64) {
    add_timer(shared, owner, id, wait);
}

pub(super) fn clear_timer(shared: &Shared, owner: &str, id: u32) {
    shared
        .timers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(_, other), name| *other != id || name != owner);
}

fn storage_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let file = std::fs::metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

pub(super) fn read_storage(shared: &Shared, owner: &str) -> Option<String> {
    let path = storage_path(owner);
    let stamp = storage_stamp(&path);
    let mut failed = false;
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => {
            if let Err(err) = serde_json::from_slice::<BTreeMap<String, &serde_json::value::RawValue>>(&bytes) {
                failed = std::fs::write(path.with_extension("json.bad"), &bytes).is_err();
                log(&format!("{owner}: storage is damaged: {err}"));
            }
            Some(bytes)
        }
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                failed = true;
                log(&format!("{owner}: storage could not be read: {err}"));
            }
            None
        }
    };
    shared
        .storage
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(owner.to_owned(), StorageRead { stamp, failed });
    String::from_utf8(bytes?).ok()
}

pub(super) fn write_storage(shared: &Shared, owner: &str, json: &str) -> Option<bool> {
    let path = storage_path(owner);
    let mut reads = shared.storage.lock().unwrap_or_else(|e| e.into_inner());
    let read = reads.entry(owner.to_owned()).or_default();
    if read.failed {
        if std::fs::File::open(&path).is_ok() {
            return Some(false);
        }
        log(&format!("{owner}: storage could not be read, so it is not replaced"));
        return None;
    }
    let _held = settings_model::hold_files(&home().join("plugins-data"));
    let now = storage_stamp(&path);
    if now.is_some() && now != read.stamp {
        return Some(false);
    }
    let tmp = path.with_extension("json.tmp");
    let written = std::fs::create_dir_all(home().join("plugins-data"))
        .and_then(|()| std::fs::write(&tmp, json))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(err) = written {
        log(&format!("{owner}: storage could not be saved: {err}"));
        return None;
    }
    read.stamp = storage_stamp(&path);
    Some(true)
}

pub(super) fn request_id(shared: &Shared) -> u32 {
    shared
        .next_request
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.wrapping_add(1).max(1)))
        .map_or(1, |n| n.wrapping_add(1).max(1))
}

fn settle(
    shared: &Shared,
    plugin: String,
    id: u32,
    include_bytes: bool,
) -> impl FnOnce(Result<rest::Response, String>) + Send + 'static {
    let replies = shared.message_replies.lock().unwrap_or_else(|e| e.into_inner()).clone();
    move |result| {
        let json = match result {
            Ok(mut response) => {
                let effective_url = response.headers.remove("x-equicord-effective-url");
                let mut payload = json!({
                    "status": response.status,
                    "headers": response.headers,
                    "text": response.text,
                });
                if let Some(url) = effective_url {
                    payload["url"] = Value::String(url);
                }
                if include_bytes && response.bytes.len() <= 8 * 1024 * 1024 {
                    payload["bytesBase64"] = Value::String(b64_encode(&response.bytes));
                }
                payload
            }
            Err(error) => json!({ "error": error }),
        };
        let task = Task::Settled {
            plugin,
            id,
            json: json.to_string(),
        };
        if let Some(replies) = replies {
            let _ = replies.send(MessageReply(Some(task)));
        } else {
            super::send(task);
        }
    }
}

pub(super) fn request(shared: &Shared, owner: &str, id: u32, json: &str) {
    rest::send(json, settle(shared, owner.to_owned(), id, false));
}

pub(super) fn fetch(shared: &Shared, owner: &str, id: u32, json: &str) {
    let request: Value = serde_json::from_str(json).unwrap_or_default();
    if let Some(b64) = request["bodyBase64"].as_str() {
        rest::external_raw(&request, b64_decode(b64), settle(shared, owner.to_owned(), id, true));
    } else if let Some(body) = request["body"].as_str() {
        rest::external_raw(
            &request,
            body.as_bytes().to_vec(),
            settle(shared, owner.to_owned(), id, true),
        );
    } else {
        rest::external(&request, settle(shared, owner.to_owned(), id, true));
    }
}

pub(super) fn get_user(id: &str) -> Option<String> {
    #[cfg(any(windows, target_os = "macos"))]
    return id
        .parse()
        .ok()
        .and_then(crate::api::users::get)
        .map(|user| user.to_string());
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = id;
        None
    }
}

pub(super) fn pick_file(owner: &str, id: u32) {
    let plugin = owner.to_owned();
    std::thread::spawn(move || {
        let payload = match crate::components::settings::tabs::backup_restore::pick_json_path(None) {
            None => json!({ "file": true, "cancelled": true }),
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(text) if text.len() <= settings_model::TEXT_LIMIT * 4 => {
                    json!({ "file": true, "text": text })
                }
                Ok(_) => json!({ "file": true, "error": "file is too large" }),
                Err(err) => json!({ "file": true, "error": err.to_string() }),
            },
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn pick_files(owner: &str, id: u32, accept: &str, multiple: bool) {
    let plugin = owner.to_owned();
    let extensions: Vec<String> = accept
        .split(',')
        .filter_map(|entry| entry.trim().strip_prefix('.'))
        .filter(|ext| !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .collect();
    std::thread::spawn(move || {
        let paths = crate::components::settings::tabs::backup_restore::pick_paths(&extensions, multiple);
        let total: u64 = paths
            .iter()
            .map(|path| std::fs::metadata(path).map_or(0, |meta| meta.len()))
            .sum();
        let payload = if paths.is_empty() {
            json!({ "file": true, "cancelled": true })
        } else if total > 32 << 20 {
            json!({ "file": true, "error": "file is too large" })
        } else {
            paths
                .iter()
                .map(|path| {
                    let bytes = std::fs::read(path)?;
                    let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
                    Ok(json!({ "name": name.unwrap_or_default(), "bytesBase64": b64_encode(&bytes) }))
                })
                .collect::<std::io::Result<Vec<Value>>>()
                .map_or_else(
                    |err| json!({ "file": true, "error": err.to_string() }),
                    |files| json!({ "file": true, "files": files }),
                )
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn read_upload(owner: &str, id: u32, upload: u32, offset: f64) {
    let plugin = owner.to_owned();
    let path = crate::plugin_api::commands::UPLOADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(at, owner, _)| *at == u64::from(upload) && *owner == plugin)
        .map(|(_, _, path)| path.clone());
    std::thread::spawn(move || {
        let chunk = path.map(|path| {
            std::fs::File::open(path).and_then(|mut file| {
                let size = file.metadata()?.len();
                file.seek(SeekFrom::Start(offset as u64))?;
                let mut chunk = Vec::new();
                file.take(UPLOAD_CHUNK).read_to_end(&mut chunk)?;
                Ok((size, chunk))
            })
        });
        let payload = match chunk {
            None => json!({ "file": true, "error": "the upload is gone" }),
            Some(Ok((size, chunk))) => {
                UPLOAD_CHUNKS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert((plugin.clone(), id), chunk);
                json!({ "file": true, "size": size })
            }
            Some(Err(err)) => json!({ "file": true, "error": err.to_string() }),
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn draft_uploads(owner: &str, id: u32, channel: &str, op: String, args: &str) {
    use crate::patches::draft_uploads::{Answer, run};
    let plugin = owner.to_owned();
    let channel = channel.parse().unwrap_or_default();
    let args = serde_json::from_str(args).unwrap_or_default();
    std::thread::spawn(move || {
        let payload = match run(channel, &op, &args) {
            Ok(Answer::Value(value)) => json!({ "file": true, "value": value }),
            Ok(Answer::Bytes(bytes)) => {
                UPLOAD_CHUNKS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert((plugin.clone(), id), bytes);
                json!({ "file": true, "bytes": true })
            }
            Ok(Answer::Path(_)) => json!({ "file": true, "error": "the attachment was not read" }),
            Err(error) => json!({ "file": true, "error": error }),
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn take_upload_chunk(owner: &str, id: u32) -> Vec<u8> {
    UPLOAD_CHUNKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&(owner.to_owned(), id))
        .unwrap_or_default()
}

pub(super) fn clear_upload_chunks(owner: &str) {
    UPLOAD_CHUNKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(name, _), _| name != owner);
}

pub(super) fn save_file(owner: &str, id: u32, default_name: String, content: String) {
    let plugin = owner.to_owned();
    std::thread::spawn(move || {
        let payload = match crate::components::settings::tabs::backup_restore::pick_json_path(Some(&default_name)) {
            None => json!({ "file": true, "saved": false }),
            Some(path) => match std::fs::write(&path, content) {
                Ok(()) => json!({ "file": true, "saved": true }),
                Err(err) => json!({ "file": true, "error": err.to_string() }),
            },
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn save_bytes(owner: &str, id: u32, default_name: String, bytes: Vec<u8>, open_text: bool, reveal: bool) {
    let plugin = owner.to_owned();
    std::thread::spawn(move || {
        let payload = match crate::components::settings::tabs::backup_restore::save_path(&default_name) {
            None => json!({ "file": true, "saved": false }),
            Some(path) => match std::fs::write(&path, bytes) {
                Ok(()) => {
                    if open_text
                        && path.is_absolute()
                        && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
                    {
                        crate::components::settings::tabs::equicord::open(path.as_os_str());
                    } else if reveal {
                        crate::plugins::natives::reveal_saved_file(path);
                    }
                    json!({ "file": true, "saved": true })
                }
                Err(err) => json!({ "file": true, "error": err.to_string() }),
            },
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn zip(entries: &[(String, Vec<u8>)], level: u8) -> Vec<u8> {
    crate::patches::auto_zipper::zip(entries, level.min(10))
}

pub(super) fn store_query(op: &str, arg1: &str, arg2: &str) -> String {
    if op == "activeChannelId" {
        let channel_id = crate::plugin_api::extensions::live_context().channel_id;
        return if channel_id != 0 {
            Value::String(channel_id.to_string())
        } else {
            Value::Null
        }
        .to_string();
    }
    if op == "windowFocused" {
        return Value::Bool(crate::plugin_api::notifications::card::focused()).to_string();
    }
    crate::api::state::query_json(op, arg1, arg2)
}

pub(super) fn frecency_op(op: &str, proto: &str) -> String {
    match op {
        "set" => crate::plugin_api::frecency::set(proto),
        "encodeFavoriteGif" => {
            return serde_json::from_str(proto)
                .ok()
                .and_then(|input| crate::plugin_api::frecency::gif_patch(&input))
                .unwrap_or_else(|| "invalid".to_owned());
        }
        "encodeEmojiOrder" => {
            return serde_json::from_str::<Vec<String>>(proto)
                .map(|ids| crate::plugin_api::frecency::emoji_order(&ids))
                .unwrap_or_default();
        }
        "merge" => crate::plugin_api::frecency::ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({
                "settings": { "type": 2, "proto": proto }, "partial": true
            }),
        ),
        _ => {}
    }
    crate::plugin_api::frecency::current()
}

pub(super) fn register_command(owner: &str, cmd: &str, definition: &str) -> bool {
    let definition: Value = serde_json::from_str(definition).unwrap_or_default();
    crate::plugin_api::commands::register(owner, cmd, &definition)
}

pub(super) fn unregister_command(owner: &str, cmd: &str) {
    crate::plugin_api::commands::unregister(owner, cmd);
}

pub(super) fn dispatch_local(event: &str, data: &str) -> Option<String> {
    crate::api::gateway::dispatch_local(event, data).err()
}

pub(super) fn send_bot_message(channel_id: &str, message: &str) -> String {
    let message = serde_json::from_str(message).unwrap_or_default();
    crate::plugin_api::commands::send_bot_message(channel_id, &message).to_string()
}

pub(super) fn generate_id() -> String {
    crate::plugin_api::commands::generate_id()
}

pub(super) fn take_command_args(content: &str) -> Option<String> {
    crate::plugin_api::commands::take_native_args(content)
}

pub(super) fn list_commands() -> String {
    crate::plugin_api::commands::list().to_string()
}

pub(super) fn data_store_op(store: Option<&str>, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match crate::api::datastore::dispatch(store, op, &payload) {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn notification_op(op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "show" => json!(crate::plugin_api::notifications::show_rich(&payload)).to_string(),
        "openLog" => {
            crate::components::settings::tabs::equicord::open_notification_log();
            Value::Null.to_string()
        }
        "log" => crate::plugin_api::notifications::log_entries().to_string(),
        "delete" => Value::Bool(
            payload["id"]
                .as_str()
                .is_some_and(crate::plugin_api::notifications::delete_entry),
        )
        .to_string(),
        "clear" => {
            crate::plugin_api::notifications::clear_log();
            Value::Null.to_string()
        }
        _ => Value::Null.to_string(),
    }
}

pub(super) fn member_decorator_op(owner: &str, op: &str, payload: &str) -> String {
    use crate::plugin_api::member_list_decorators;
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "add" => match member_list_decorators::register(owner, &payload) {
            Ok(()) => return json!({ "ok": true }).to_string(),
            Err(error) => return json!({ "error": error }).to_string(),
        },
        "remove" => {
            member_list_decorators::unregister(owner, payload["identifier"].as_str().unwrap_or_default());
        }
        "answer" => {
            for row in payload.as_array().into_iter().flatten() {
                member_list_decorators::answer(owner, row);
            }
        }
        "refresh" => {
            member_list_decorators::refresh(payload["userId"].as_str().and_then(|id| id.parse().ok()));
        }
        _ => {}
    }
    Value::Null.to_string()
}

pub(super) fn badge_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "add" => match crate::plugin_api::badges::register(owner, &payload) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "remove" => json!({
            "ok": payload["key"].as_u64().is_some_and(|key| crate::plugin_api::badges::unregister(owner, key))
        }),
        "answer" => {
            crate::plugin_api::badges::answer(owner, &payload);
            Value::Null
        }
        "get" => crate::plugin_api::badges::get_for_user(
            payload["userId"].as_str().unwrap_or_default(),
            payload["guildId"].as_str().unwrap_or_default(),
        ),
        "every" => crate::plugin_api::badges::every_badge(payload["userId"].as_str().unwrap_or_default(), "")
            .into_iter()
            .map(|badge| badge.value)
            .collect(),
        "arrange" => {
            crate::plugin_api::badges::arrange(&payload);
            Value::Null
        }
        "list" => crate::plugin_api::badges::list_plugin_badges(),
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn settings_tab(owner: &str, op: &str) -> bool {
    use crate::components::{gpui, settings};
    match op {
        "open" => {
            return settings::tab_title(owner).is_some_and(|title| {
                gpui::open_custom_view_modal(title, gpui::MODAL_SIZE_XL, |g, title| {
                    const HEIGHT: f32 = 540.0;
                    #[cfg(all(windows, target_arch = "x86_64"))]
                    let scroll = g
                        .tracks_scroll_offsets()
                        .then(|| (-g.menu_scroll_offset("settings-tab"), HEIGHT));
                    #[cfg(not(all(windows, target_arch = "x86_64")))]
                    let scroll = None;
                    g.scroll_box(
                        "settings-tab",
                        None,
                        Some(HEIGHT),
                        None,
                        false,
                        settings::render_tab(g, title, scroll),
                    )
                })
            });
        }
        "refresh" => {
            let _ = crate::plugin_api::notifications::on_app(gpui::Gpui::notify_current_view);
            let _ = gpui::redraw_view();
        }
        _ => return false,
    }
    true
}

pub(super) fn icon_names() -> Vec<String> {
    crate::components::gpui::ICONS
        .get()
        .into_iter()
        .flatten()
        .map(|(name, _)| name.clone())
        .collect()
}

pub(super) fn settings_op(op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match settings_api::dispatch(op, &payload) {
        Ok(value) => value,
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn plugin_info(shared: &Shared, name: Option<&str>) -> String {
    let all = plugins::all();
    let Some(name) = name else {
        return json!(all.iter().map(|plugin| plugin.name).collect::<Vec<_>>()).to_string();
    };
    let Some(plugin) = all.into_iter().find(|plugin| plugin.name == name) else {
        return "null".to_owned();
    };
    let started = match shared
        .scripted
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(plugin.name)
    {
        true => shared
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(plugin.name),
        false => plugin.enabled(),
    };
    json!({
        "name": plugin.name,
        "description": plugin.description,
        "authors": plugin.authors.iter().map(|dev| json!({ "name": dev.name, "id": dev.id.to_string() })).collect::<Vec<_>>(),
        "tags": plugin.tags,
        "required": plugin.required,
        "enabledByDefault": plugin.enabled_by_default,
        "requiresRestart": plugin.restart_needed,
        "started": started,
    })
    .to_string()
}

pub(super) fn cloud_request(owner: &str, op: &str, id: u32, payload: &str) {
    let plugin = owner.to_owned();
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    crate::plugin_api::settings_sync::request(op, &payload, move |result| {
        let json = match result {
            Ok(value) => json!({ "value": value }),
            Err(error) => json!({ "error": error }),
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: json.to_string(),
        });
    });
}

pub(super) fn sync_op(op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match crate::plugin_api::settings_sync::dispatch(op, &payload) {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn gateway_op_name(code: f64) -> &'static str {
    let op = code as u8;
    if f64::from(op) == code {
        crate::api::gateway::op_name(op)
    } else {
        crate::api::gateway::UNKNOWN_OP
    }
}

pub(super) fn send_gateway(op: u8, d_json: &str) -> String {
    let d: Value = serde_json::from_str(d_json).unwrap_or(Value::Null);
    match crate::api::gateway::enqueue_send(op, &d) {
        Ok(()) => json!({ "ok": true }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn update_message(channel_id: &str, message_id: &str, patch_json: &str) -> bool {
    let Ok(patch @ Value::Object(_)) = serde_json::from_str(patch_json) else {
        return false;
    };
    super::update_message(channel_id, message_id, patch)
}

pub(super) fn overlay(owner: &str, frame: &str) -> String {
    crate::plugin_api::overlay::update(owner, frame)
}

pub(super) fn extension_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "register" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target = payload["target"].as_str().unwrap_or_default();
            let id = payload["id"].as_str().unwrap_or_default();
            let meta = payload["meta"].clone();
            match crate::plugin_api::extensions::register(owner, slot, target, id, meta) {
                Ok(()) => json!({ "ok": true }),
                Err(error) => json!({ "error": error }),
            }
        }
        "unregister" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target = payload["target"].as_str().unwrap_or_default();
            let id = payload["id"].as_str().unwrap_or_default();
            json!({ "ok": crate::plugin_api::extensions::unregister(owner, slot, target, id) })
        }
        "update" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target = payload["target"].as_str().unwrap_or_default();
            let id = payload["id"].as_str().unwrap_or_default();
            let patch = payload["patch"].clone();
            json!({ "ok": crate::plugin_api::extensions::update(owner, slot, target, id, patch) })
        }
        "list" => crate::plugin_api::extensions::list(
            payload["slot"].as_str().filter(|s| !s.is_empty()),
            payload["target"].as_str().filter(|s| !s.is_empty()),
        ),
        "counts" => crate::plugin_api::extensions::counts(),
        "addNicknameIcon" => {
            let priority = match payload["priority"].as_str() {
                Some("Infinity") => f64::INFINITY,
                Some("-Infinity") => f64::NEG_INFINITY,
                _ => payload["priority"].as_f64().unwrap_or_default(),
            };
            crate::plugin_api::nickname_icons::register(owner, payload["id"].as_str().unwrap_or_default(), priority);
            json!({ "ok": true })
        }
        "removeNicknameIcon" => json!({
            "ok": crate::plugin_api::nickname_icons::remove(payload["id"].as_str().unwrap_or_default())
        }),
        "nicknameIconResult" => json!({
            "ok": crate::plugin_api::nickname_icons::accept(owner, &payload)
        }),
        "addProfileSection" => {
            let priority = match payload["priority"].as_str() {
                Some("Infinity") => f64::INFINITY,
                Some("-Infinity") => f64::NEG_INFINITY,
                _ => payload["priority"].as_f64().unwrap_or_default(),
            };
            crate::plugin_api::profile_sections::register(
                owner,
                payload["id"].as_str().unwrap_or_default(),
                priority,
                crate::plugin_api::profile_sections::kind(&payload),
                payload["includeModal"].as_bool() == Some(true),
                payload["label"].as_str().unwrap_or_default(),
            );
            json!({ "ok": true })
        }
        "removeProfileSection" => json!({
            "ok": crate::plugin_api::profile_sections::remove(
                owner,
                payload["id"].as_str().unwrap_or_default(),
                crate::plugin_api::profile_sections::kind(&payload),
            )
        }),
        "profileTabSelected" => json!({
            "ok": crate::plugin_api::profile_sections::tab_selected(owner, &payload)
        }),
        "refreshProfileTab" => {
            if let Some(user) = payload["userId"].as_str().and_then(|id| id.parse().ok())
                && let Some(id) = payload["id"].as_str()
            {
                crate::plugin_api::profile_sections::refresh_tab(user, owner, id, None);
            }
            Value::Null
        }
        "profileSectionResult" => json!({
            "ok": crate::plugin_api::profile_sections::accept(owner, &payload)
        }),
        "removeMessageAccessory" => json!({
            "ok": crate::plugin_api::extensions::unregister_accessory_factory(payload["id"].as_str().unwrap_or_default())
        }),
        "messageAccessoryResult" => json!({
            "ok": message_accessories::accept(message_accessories::ACCESSORY, owner, &payload)
        }),
        "messageDecorationResult" => json!({
            "ok": message_accessories::accept(message_accessories::DECORATION, owner, &payload)
        }),
        "refreshMessageAccessories" => {
            message_accessories::refresh_accessories(payload["messageId"].as_str());
            Value::Null
        }
        "refreshMessageDecorations" => {
            message_accessories::refresh_decorations(payload["userId"].as_str());
            Value::Null
        }
        "messagePopoverResult" => json!({
            "ok": message_accessories::accept(message_accessories::POPOVER, owner, &payload)
        }),
        "setHidden" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target_owner = payload["owner"].as_str().unwrap_or(owner);
            let id = payload["id"].as_str().unwrap_or_default();
            let hidden = payload["hidden"].as_bool().unwrap_or(false);
            crate::plugin_api::extensions::set_hidden(slot, target_owner, id, hidden);
            json!({ "ok": true })
        }
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn notice_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "show" => match crate::plugin_api::notices::show(owner, &payload) {
            Ok(id) => json!({ "id": id }),
            Err(error) => json!({ "error": error }),
        },
        "pop" => crate::plugin_api::notices::pop().unwrap_or(Value::Null),
        "dismiss" => json!({
            "ok": payload["id"].as_str().is_some_and(crate::plugin_api::notices::dismiss)
        }),
        "current" => crate::plugin_api::notices::current().unwrap_or(Value::Null),
        "list" => crate::plugin_api::notices::list(),
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn style_op(shared: &Shared, owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "getQuickCss" => json!({ "value": crate::api::styles::get_quick_css() }),
        "setQuickCss" => match crate::api::styles::set_quick_css(payload["css"].as_str().unwrap_or_default()) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "listThemes" => json!({ "value": crate::api::styles::list_themes() }),
        "readTheme" => match crate::api::styles::read_theme(payload["name"].as_str().unwrap_or_default()) {
            Ok(css) => json!({ "value": css }),
            Err(error) => json!({ "error": error }),
        },
        "writeTheme" => match crate::api::styles::write_theme(
            payload["name"].as_str().unwrap_or_default(),
            payload["css"].as_str().unwrap_or_default(),
        ) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "deleteTheme" => match crate::api::styles::delete_theme(payload["name"].as_str().unwrap_or_default()) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "register" if !shared.running.lock().unwrap_or_else(|e| e.into_inner()).contains(owner) => {
            json!({ "ok": false })
        }
        "register" => match crate::api::styles::register_style(
            owner,
            payload["id"].as_str().unwrap_or_default(),
            payload["css"].as_str().unwrap_or_default(),
        ) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "setEnabled" => json!({
            "ok": crate::api::styles::set_style_enabled(
                owner,
                payload["id"].as_str().unwrap_or_default(),
                payload["enabled"].as_bool().unwrap_or(true),
            )
        }),
        "unregister" => json!({
            "ok": crate::api::styles::unregister_style(owner, payload["id"].as_str().unwrap_or_default())
        }),
        "list" => json!({ "value": crate::api::styles::list_styles() }),
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn user_settings_op(op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "get" => {
            json!({ "value": crate::plugin_api::user_settings::get(payload["key"].as_str().unwrap_or_default()) })
        }
        "getAll" => json!({ "value": crate::plugin_api::user_settings::get_all() }),
        "getProto" => json!({ "value": crate::plugin_api::user_settings::get_proto() }),
        "definitions" => json!({ "value": crate::plugin_api::user_settings::definitions() }),
        "getSetting" => json!({
            "value": crate::plugin_api::user_settings::get_setting(
                payload["group"].as_str().unwrap_or_default(),
                payload["name"].as_str().unwrap_or_default()
            )
        }),
        "updateSetting" => crate::plugin_api::user_settings::update_setting(
            payload["group"].as_str().unwrap_or_default(),
            payload["name"].as_str().unwrap_or_default(),
            &payload["value"],
        ),
        "applyPatch" => {
            crate::plugin_api::user_settings::apply_local_patch(&payload["patch"]);
            json!({ "ok": true })
        }
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn audio_op(shared: &Shared, owner: &str, op: &str, id: u32, value: &str) {
    let value = serde_json::from_str(value).unwrap_or_default();
    let mut queue = shared.audio.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(op) = audio_player::Op::read(op, &value).filter(|_| queue.len() < MOST_AUDIO_OPS) {
        queue.push_back((owner.to_owned(), id, op));
    }
}

pub(super) fn audio_type(audio: &str) -> &'static str {
    audio_player::kind(audio)
}

pub(super) fn audio_names() -> Vec<&'static str> {
    audio_player::default_audio_names()
}

pub(super) fn soundpacks() -> Vec<&'static str> {
    audio_player::soundpacks()
}

pub(super) fn soundpack_map(pack: String) -> BTreeMap<String, String> {
    audio_player::soundpack_map(pack)
}

pub(super) fn local_socket_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "sendUdp" => match payload["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p >= 1)
        {
            Some(port) => {
                let data = payload["data"].as_str().unwrap_or_default();
                match crate::api::local_net::send_udp(port, data.as_bytes()) {
                    Ok(bytes) => json!({ "ok": true, "bytes": bytes }),
                    Err(error) => json!({ "error": error }),
                }
            }
            None => json!({ "error": "UDP port must be between 1 and 65535" }),
        },
        "connectWs" => {
            let url = payload["url"].as_str().unwrap_or_default();
            let plugin_name = owner.to_owned();
            let sink = Arc::new(move |id: u64, kind: &str, data: Value| {
                super::send(Task::LocalWsEvent {
                    plugin: plugin_name.clone(),
                    id,
                    kind: kind.to_owned(),
                    data: data.to_string(),
                });
            });
            match crate::api::local_net::connect_ws(owner, url, sink) {
                Ok(id) => json!({ "id": id }),
                Err(error) => json!({ "error": error }),
            }
        }
        "sendWs" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let data = payload["data"].as_str().unwrap_or_default();
            match crate::api::local_net::send_ws(owner, id, data) {
                Ok(()) => json!({ "ok": true }),
                Err(error) => json!({ "error": error }),
            }
        }
        "closeWs" => {
            json!({ "ok": crate::api::local_net::close_ws(owner, payload["id"].as_u64().unwrap_or(0)) })
        }
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn modal_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    let title = payload["title"].as_str().unwrap_or("Deadbolt").to_owned();
    let body = payload["body"]
        .as_str()
        .or_else(|| payload["message"].as_str())
        .unwrap_or_default()
        .to_owned();
    match op {
        "alert" => {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let opened = crate::components::gpui::open_plugin_info(title.clone(), body.clone());
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let opened = false;
            if !opened {
                let toast = if body.is_empty() {
                    title
                } else {
                    format!("{title}: {body}")
                };
                crate::plugin_api::notifications::show_with_kind(toast, 0);
            }
            json!({ "ok": true, "native": opened })
        }
        "confirm" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let confirm = payload["confirmText"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Confirm")
                .to_owned();
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let opened = crate::components::gpui::open_plugin_confirm(
                id,
                owner.to_owned(),
                title.clone(),
                body.clone(),
                confirm,
            );
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let opened = false;
            if !opened {
                let toast = if body.is_empty() {
                    title
                } else {
                    format!("{title}: {body}")
                };
                crate::plugin_api::notifications::show_with_kind(toast, 0);
            }
            json!({ "ok": true, "native": opened, "id": id })
        }
        "openCustom" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let title = payload["title"].as_str().unwrap_or("").to_owned();
            let size = payload["size"].as_str();
            let body = payload["body"].clone();
            let footer = payload["footer"].as_array().cloned().unwrap_or_default();
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let opened = crate::components::plugin_modal::open_custom(id, owner.to_owned(), title, size, body, footer);
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let opened = false;
            json!({ "ok": true, "native": opened, "id": id })
        }
        "updateCustom" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let title = payload["title"].as_str().map(str::to_owned);
            let size = payload["size"].as_str();
            let body = payload.get("body").cloned();
            let footer = payload["footer"].as_array().cloned();
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let updated = crate::components::plugin_modal::update_custom(id, owner, title, size, body, footer);
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let updated = false;
            json!({ "ok": updated, "id": id })
        }
        "closeCustom" | "actionFailed" => {
            let failed = op == "actionFailed";
            let id = payload["id"].as_u64().unwrap_or(0);
            if failed
                && (!plugins::is_enabled("CrashHandler", false, true)
                    || !settings_model::get_or("plugins.CrashHandler.attemptToPreventCrashes", true))
            {
                return json!({ "ok": false, "id": id }).to_string();
            }
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let closed = crate::components::plugin_modal::close_custom(id, owner);
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let closed = false;
            if closed && failed {
                super::dispatch_event("equicord:modal-failed", json!({ "owner": owner }));
            }
            json!({ "ok": closed, "id": id })
        }
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn natives() -> Vec<&'static str> {
    plugins::natives::names()
}

pub(super) fn call_native(name: &str, args: &str) -> String {
    let args = serde_json::from_str(args).unwrap_or_default();
    match plugins::natives::call(name, &args) {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(super) fn surface_target_json(target: crate::plugin_api::surface_classes::PointerTarget) -> Value {
    let element = |target: &crate::plugin_api::surface_classes::PointerTarget| {
        json!({
            "id": target.id.to_string(),
            "surface": target.surface,
            "bounds": target.bounds,
            "nativeId": target.native_id,
            "nativeKey": target.native_key.map(|key| key.to_string()),
        })
    };
    let mut snapshot = element(&target);
    snapshot["parents"] = Value::Array(target.ancestors().map(element).collect());
    snapshot
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(super) fn focus_target_json(target: crate::plugin_api::surface_classes::FocusTarget) -> Value {
    if let Some(element) = target.element {
        return surface_target_json(element);
    }
    let [generation, index] = target.key;
    json!({ "id": format!("focus:{generation}:{index}") })
}

pub(super) fn release_owner(shared: &Shared, name: &str) {
    crate::components::settings::set_tab(name, false);
    for surface in crate::plugin_api::surface_classes::release(name) {
        super::send(Task::RefreshSurface {
            owner: name.to_owned(),
            surface: surface.to_owned(),
        });
    }
    #[cfg(windows)]
    super::TOOLBOX
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(name);
    let keys: Vec<_> = shared
        .subscriptions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .cloned()
        .collect();
    for (kind, event) in keys {
        unsubscribe(shared, name, &kind, &event);
    }
    shared
        .timers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|_, owner| owner != name);
    shared
        .audio
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(owner, ..)| owner != name);
    shared.settings.lock().unwrap_or_else(|e| e.into_inner()).remove(name);
    clear_upload_chunks(name);
    clear_registries(name);
}

pub(super) fn clear_registries(name: &str) {
    crate::components::settings::set_tab(name, false);
    crate::plugin_api::commands::clear_owner(name);
    crate::plugin_api::badges::clear_owner(name);
    crate::plugin_api::nickname_icons::clear_owner(name);
    crate::plugin_api::profile_sections::clear_owner(name);
    crate::plugin_api::member_list_decorators::clear_owner(name);
    crate::plugin_api::extensions::clear_owner(name);
    crate::plugin_api::overlay::update(name, "[]");
    crate::plugin_api::notices::clear_owner(name);
    crate::api::styles::clear_owner(name);
    crate::plugin_api::audio_player::clear_owner(name);
    crate::api::local_net::clear_owner(name);
    crate::components::plugin_modal::clear_owner(name);
}

pub(super) fn drop_shared(shared: &Shared, names: impl IntoIterator<Item = &'static str>) {
    for (id, _) in shared.subscriptions.lock().unwrap_or_else(|e| e.into_inner()).values() {
        gateway::remove(*id);
    }
    #[cfg(windows)]
    super::TOOLBOX.lock().unwrap_or_else(|error| error.into_inner()).clear();
    shared.settings.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for name in names {
        clear_upload_chunks(name);
        clear_registries(name);
    }
}

#[cfg(not(feature = "quickjs"))]
pub(super) fn call_json(shared: &Shared, owner: &str, method: &str, args: &[Value]) -> Result<Value, String> {
    let str_arg = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or_default();
    let opt_str = |i: usize| args.get(i).and_then(Value::as_str);
    let u32_arg = |i: usize| args.get(i).and_then(Value::as_u64).unwrap_or_default() as u32;
    let f64_arg = |i: usize| args.get(i).and_then(Value::as_f64).unwrap_or_default();
    let bool_arg = |i: usize| args.get(i).and_then(Value::as_bool).unwrap_or(false);

    Ok(match method {
        "host.surfaceClassesAvailable" => Value::Bool(surface_classes_available(opt_str(0).map(str::to_owned))),
        "host.surfaceData" => Value::String(surface_data(str_arg(0))),
        "host.publishSurfaceProps" => {
            publish_surface_props(owner, str_arg(0), u32_arg(1), str_arg(2)).map_or(Value::Null, Value::String)
        }
        "host.removeSurfaceProvider" => {
            remove_surface_provider(owner, str_arg(0), u32_arg(1));
            Value::Null
        }
        "host.requestSurfaceRefresh" => {
            request_surface_refresh(owner, str_arg(0).to_owned());
            Value::Null
        }
        "host.log" => {
            log_message(owner, str_arg(0), str_arg(1));
            Value::Null
        }
        "host.getSetting" => get_setting(shared, owner, str_arg(0)).map_or(Value::Null, Value::String),
        "host.setSetting" => Value::Bool(set_setting(shared, owner, str_arg(0), str_arg(1), bool_arg(2))),
        "host.defineSettings" => {
            define_settings(shared, owner, str_arg(0));
            Value::Null
        }
        "host.subscribe" => {
            subscribe(shared, owner, str_arg(0), str_arg(1));
            Value::Null
        }
        "host.unsubscribe" => {
            unsubscribe(shared, owner, str_arg(0), str_arg(1));
            Value::Null
        }
        "host.setTimer" => json!(set_timer(shared, owner, f64_arg(0))),
        "host.restartTimer" => {
            restart_timer(shared, owner, u32_arg(0), f64_arg(1));
            Value::Null
        }
        "host.clearTimer" => {
            clear_timer(shared, owner, u32_arg(0));
            Value::Null
        }
        "host.readStorage" => read_storage(shared, owner).map_or(Value::Null, Value::String),
        "host.writeStorage" => write_storage(shared, owner, str_arg(0)).map_or(Value::Null, Value::Bool),
        "host.requestId" => json!(request_id(shared)),
        "host.request" => {
            request(shared, owner, u32_arg(0), str_arg(1));
            Value::Null
        }
        "host.fetch" => {
            fetch(shared, owner, u32_arg(0), str_arg(1));
            Value::Null
        }
        "host.getUser" => get_user(str_arg(0)).map_or(Value::Null, Value::String),
        "host.pickFile" => {
            pick_file(owner, u32_arg(0));
            Value::Null
        }
        "host.pickFiles" => {
            pick_files(owner, u32_arg(0), str_arg(1), bool_arg(2));
            Value::Null
        }
        "host.readUpload" => {
            read_upload(owner, u32_arg(0), u32_arg(1), f64_arg(2));
            Value::Null
        }
        "host.takeUploadChunk" => Value::String(b64_encode(&take_upload_chunk(owner, u32_arg(0)))),
        "host.saveFile" => {
            save_file(owner, u32_arg(0), str_arg(1).to_owned(), str_arg(2).to_owned());
            Value::Null
        }
        "host.saveBytes" => {
            let bytes = b64_decode(str_arg(2));
            save_bytes(
                owner,
                u32_arg(0),
                str_arg(1).to_owned(),
                bytes,
                bool_arg(3),
                bool_arg(4),
            );
            Value::Null
        }
        "host.image" => {
            let id = u32_arg(0);
            let op = str_arg(1);
            let items = args.get(2).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let width = u32_arg(3);
            let height = u32_arg(4);
            match crate::plugin_api::images::stardust::prepare(op, items, width, height) {
                Ok((slot, job)) => {
                    let plugin = owner.to_owned();
                    if let Err(err) = std::thread::Builder::new()
                        .name("equicord-image".into())
                        .spawn(move || {
                            let result = job.run().map_err(|err| err.to_string());
                            super::send(Task::Image {
                                plugin,
                                id,
                                result,
                                slot,
                            });
                        })
                    {
                        return Ok(json!({ "error": err.to_string() }));
                    }
                    Value::Null
                }
                Err(error) => json!({ "error": error }),
            }
        }
        "host.zip" => {
            let names = args.first().and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let files = args.get(1).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let level = u32_arg(2) as u8;
            let entries: Vec<(String, Vec<u8>)> = names
                .iter()
                .zip(files)
                .map(|(name, file)| {
                    (
                        name.as_str().unwrap_or_default().to_owned(),
                        b64_decode(file.as_str().unwrap_or_default()),
                    )
                })
                .collect();
            Value::String(b64_encode(&zip(&entries, level)))
        }
        "host.storeQuery" => Value::String(store_query(str_arg(0), str_arg(1), str_arg(2))),
        "host.frecencyOp" => Value::String(frecency_op(str_arg(0), str_arg(1))),
        "host.registerCommand" => Value::Bool(register_command(owner, str_arg(0), str_arg(1))),
        "host.unregisterCommand" => {
            unregister_command(owner, str_arg(0));
            Value::Null
        }
        "host.dispatchLocal" => dispatch_local(str_arg(0), str_arg(1)).map_or(Value::Null, Value::String),
        "host.sendBotMessage" => Value::String(send_bot_message(str_arg(0), str_arg(1))),
        "host.generateId" => Value::String(generate_id()),
        "host.takeCommandArgs" => take_command_args(str_arg(0)).map_or(Value::Null, Value::String),
        "host.listCommands" => Value::String(list_commands()),
        "host.dataStoreOp" => Value::String(data_store_op(opt_str(0), str_arg(1), str_arg(2))),
        "host.notificationOp" => Value::String(notification_op(str_arg(0), str_arg(1))),
        "host.memberDecoratorOp" => Value::String(member_decorator_op(owner, str_arg(0), str_arg(1))),
        "host.badgeOp" => Value::String(badge_op(owner, str_arg(0), str_arg(1))),
        "host.settingsTab" => Value::Bool(settings_tab(owner, str_arg(0))),
        "host.iconNames" => json!(icon_names()),
        "host.settingsOp" => Value::String(settings_op(str_arg(0), str_arg(1))),
        "host.pluginInfo" => Value::String(plugin_info(shared, opt_str(0))),
        "host.cloudRequest" => {
            cloud_request(owner, str_arg(0), u32_arg(1), str_arg(2));
            Value::Null
        }
        "host.syncOp" => Value::String(sync_op(str_arg(0), str_arg(1))),
        "host.gatewayOpName" => Value::String(gateway_op_name(f64_arg(0)).to_owned()),
        "host.sendGateway" => Value::String(send_gateway(u32_arg(0) as u8, str_arg(1))),
        "host.updateMessage" => Value::Bool(update_message(str_arg(0), str_arg(1), str_arg(2))),
        "host.overlay" => Value::String(overlay(owner, str_arg(0))),
        "host.extensionOp" => Value::String(extension_op(owner, str_arg(0), str_arg(1))),
        "host.noticeOp" => Value::String(notice_op(owner, str_arg(0), str_arg(1))),
        "host.styleOp" => Value::String(style_op(shared, owner, str_arg(0), str_arg(1))),
        "host.userSettingsOp" => Value::String(user_settings_op(str_arg(0), str_arg(1))),
        "host.audioOp" => {
            audio_op(shared, owner, str_arg(0), u32_arg(1), str_arg(2));
            Value::Null
        }
        "host.audioType" => Value::String(audio_type(str_arg(0)).to_owned()),
        "host.audioNames" => json!(audio_names()),
        "host.soundpacks" => json!(soundpacks()),
        "host.soundpackMap" => json!(soundpack_map(str_arg(0).to_owned())),
        "host.localSocketOp" => Value::String(local_socket_op(owner, str_arg(0), str_arg(1))),
        "host.modalOp" => Value::String(modal_op(owner, str_arg(0), str_arg(1))),
        "host.natives" => json!(natives()),
        "host.callNative" => Value::String(call_native(str_arg(0), str_arg(1))),
        _ => return Err(format!("unknown host method: {method}")),
    })
}

#[cfg(not(feature = "quickjs"))]
pub(super) fn public_fetch(request: &Value, allow: impl FnOnce(&str, &str) -> bool) -> Result<Value, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let url = request["path"].as_str().ok_or("missing URL")?;
    let origin = crate::api::fetch::origin(url)?;
    if !allow(&origin, url) {
        return Err("fetch origin is not granted".into());
    }
    if url.len() > 8192 || request["headers"].to_string().len() > 32768 {
        return Err("request headers or URL too large".into());
    }
    let body = match &request["body"] {
        Value::Null => None,
        Value::String(b64) if b64.len() <= 2 << 20 => Some((
            STANDARD.decode(b64).map_err(|_| "invalid request body")?,
            "application/octet-stream",
        )),
        _ => return Err("invalid or oversized request body".into()),
    };
    let mut response = crate::api::fetch::send(request, body, crate::api::fetch::Mode::Plugin)?;
    response.headers.remove("set-cookie");
    Ok(json!({"status": response.status, "headers": response.headers, "body": STANDARD.encode(response.bytes)}))
}
