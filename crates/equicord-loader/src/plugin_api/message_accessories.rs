use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::plugin_api::extensions::ExtensionEntry;

pub(crate) const FACTORY: &str = "messageAccessoryFactory";
const RENDER_EVENT: &str = "equicord:render-message-accessories";
const MAX_ROWS: usize = 512;
const RETRY_AFTER: Duration = Duration::from_millis(500);

type RowId = (u64, u64);
type FactoryId = (String, String);

#[derive(Default)]
struct RenderedRow {
    request: u64,
    sent: Option<Instant>,
    pending: HashSet<FactoryId>,
    nodes: HashMap<FactoryId, Value>,
}

#[derive(Default)]
struct RenderCache {
    rows: HashMap<RowId, RenderedRow>,
    order: VecDeque<RowId>,
}

static CACHE: Mutex<Option<RenderCache>> = Mutex::new(None);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

pub(crate) fn registry_changed() {
    *CACHE.lock().unwrap_or_else(|error| error.into_inner()) = None;
    super::message_decorations::request_redraw();
}

pub(crate) fn invalidate(channel: &str, message: &str) -> bool {
    if !crate::plugin_api::extensions::has_visible_slot("message_accessory") {
        return false;
    }
    let (Ok(channel), Ok(message)) = (channel.parse(), message.parse()) else {
        return false;
    };
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let Some(row) = cache.as_mut().and_then(|cache| cache.rows.get_mut(&(channel, message))) else {
        return false;
    };
    row.sent = None;
    row.pending.clear();
    true
}

pub(crate) struct AccessoryChild {
    pub position: Option<f64>,
    pub entry: Option<ExtensionEntry>,
}

pub(crate) fn resolve(
    channel: u64,
    message: u64,
    entries: Vec<ExtensionEntry>,
    rendered_content: impl FnOnce() -> Option<String>,
) -> Vec<AccessoryChild> {
    let resolve_child = |mut entry: ExtensionEntry, row: Option<&RenderedRow>| {
        let position = entry.meta["position"].as_f64();
        let entry = if is_factory(&entry) {
            row.and_then(|row| row.nodes.get(&factory_id(&entry))).map(|node| {
                entry.meta["node"] = node.clone();
                entry
            })
        } else {
            Some(entry)
        };
        AccessoryChild { position, entry }
    };
    // The upstream error boundary occupies a splice position even when its
    // renderer is empty. Keep that position until all insertions are applied.
    if channel == 0 || message == 0 || !entries.iter().any(is_factory) {
        return entries.into_iter().map(|entry| resolve_child(entry, None)).collect();
    }

    let row_id = (channel, message);
    let mut guard = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let cache = guard.get_or_insert_default();
    if !cache.rows.contains_key(&row_id) {
        if cache.order.len() == MAX_ROWS
            && let Some(oldest) = cache.order.pop_front()
        {
            cache.rows.remove(&oldest);
        }
        cache.order.push_back(row_id);
    }
    let row = cache.rows.entry(row_id).or_default();
    // GPUI never waits on QuickJS. The previous result stays visible while a new one is pending.
    let needs_request = row
        .sent
        .is_none_or(|sent| !row.pending.is_empty() && sent.elapsed() >= RETRY_AFTER);
    let request = needs_request.then(|| {
        row.request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        row.sent = Some(Instant::now());
        let factories: Vec<_> = entries
            .iter()
            .filter(|entry| is_factory(entry))
            .map(factory_id)
            .collect();
        row.pending = factories.iter().cloned().collect();
        json!({
            "channelId": channel.to_string(),
            "messageId": message.to_string(),
            "request": row.request.to_string(),
            "factories": factories,
        })
    });
    let resolved = entries
        .into_iter()
        .map(|entry| resolve_child(entry, Some(row)))
        .collect();
    drop(guard);
    if let Some(mut request) = request {
        if let Some(content) = rendered_content() {
            request["renderedContent"] = Value::String(content);
        }
        crate::bridge::dispatch_event(RENDER_EVENT, request);
        #[cfg(all(
            not(test),
            any(windows, target_os = "macos", all(target_os = "linux", target_arch = "x86_64"))
        ))]
        crate::api::state::hydrate_accessory_history(channel, message);
    }
    resolved
}

pub(crate) fn accept(owner: &str, payload: &Value) -> bool {
    let number = |field: &str| payload[field].as_str()?.parse::<u64>().ok();
    let (Some(channel), Some(message), Some(request), Some(id)) = (
        number("channelId"),
        number("messageId"),
        number("request"),
        payload["id"].as_str(),
    ) else {
        return false;
    };
    let id = (owner.to_owned(), id.to_owned());
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let Some(row) = cache.as_mut().and_then(|cache| cache.rows.get_mut(&(channel, message))) else {
        return false;
    };
    if row.request != request || !row.pending.remove(&id) {
        return false;
    }
    let node = &payload["node"];
    let changed = if node.is_object() {
        if row.nodes.get(&id) == Some(node) {
            false
        } else {
            row.nodes.insert(id, node.clone());
            true
        }
    } else {
        row.nodes.remove(&id).is_some()
    };
    drop(cache);
    if changed {
        super::message_decorations::request_redraw();
    }
    true
}

pub(crate) fn is_factory(entry: &ExtensionEntry) -> bool {
    entry.meta[FACTORY].as_bool() == Some(true)
}

fn factory_id(entry: &ExtensionEntry) -> FactoryId {
    (entry.owner.clone(), entry.id.clone())
}
