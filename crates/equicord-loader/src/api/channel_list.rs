// What plugins change in the channel list rows. The row hooks run on the UI thread every frame,
// so they only read answers kept here. A channel without an answer is asked on the JS thread
// once and shows the answer from the next frame on.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::api::message_render::color;
use crate::api::stores;

const KEPT: usize = 2048;
const WAITING: usize = 128;
const TEXT_LIMIT: usize = 100;
// A channel the state copy did not know yet is asked again after this, as the gateway may have sent it since.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Debug, Default, PartialEq)]
pub struct Rendered {
    pub decorations: Vec<Decoration>,
    pub hidden: bool,
    pub name: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Decoration {
    pub text: String,
    pub color: Option<[f32; 4]>,
    pub tooltip: Option<String>,
}

impl Rendered {
    // The name the row shows: the plugin's name or Phoenix's, then the decorations as text.
    pub fn name(&self, own: &str) -> Option<String> {
        if self.name.is_none() && self.decorations.is_empty() {
            return None;
        }
        let mut shown = self.name.clone().unwrap_or_else(|| own.to_owned());
        for decoration in &self.decorations {
            shown.push(' ');
            shown.push_str(&decoration.text);
        }
        Some(shown)
    }
}

struct Entry {
    generation: u64,
    rendered: Option<Arc<Rendered>>,
    retry: Option<Instant>,
}

#[derive(Default)]
struct State {
    generation: u64,
    entries: HashMap<u64, Entry>,
    order: VecDeque<u64>,
    waiting: usize,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static RENDERERS: AtomicUsize = AtomicUsize::new(0);
// Plugins with renderMember, which DM rows also ask about the recipient.
static MEMBER_RENDERERS: AtomicUsize = AtomicUsize::new(0);
static ASK: OnceLock<fn(u64, u64)> = OnceLock::new();
#[cfg(test)]
pub static SERIAL: Mutex<()> = Mutex::new(());

pub fn connect(ask: fn(u64, u64)) {
    let _ = ASK.set(ask);
}

pub fn set_renderers(count: usize) {
    RENDERERS.store(count, Ordering::Relaxed);
    refresh(None);
}

pub fn set_member_renderers(count: usize) {
    MEMBER_RENDERERS.store(count, Ordering::Relaxed);
    refresh(None);
}

pub fn active(dm: bool) -> bool {
    RENDERERS.load(Ordering::Relaxed) > 0 || dm && MEMBER_RENDERERS.load(Ordering::Relaxed) > 0
}

#[cfg(test)]
pub fn generation() -> u64 {
    STATE
        .lock()
        .map_or(0, |mut state| state.get_or_insert_default().generation)
}

pub fn rendered(channel: u64, dm: bool) -> Option<Arc<Rendered>> {
    if !active(dm) {
        return None;
    }
    let ask = *ASK.get()?;
    let mut state = STATE.try_lock().ok()?;
    let state = state.get_or_insert_default();
    let generation = state.generation;
    if let Some(entry) = state.entries.get(&channel) {
        if entry.generation == generation && entry.retry.is_none_or(|at| Instant::now() < at) {
            return entry.rendered.clone();
        }
    }
    if state.waiting >= WAITING {
        return None;
    }
    state.waiting += 1;
    let fresh = Entry {
        generation,
        rendered: None,
        retry: None,
    };
    if state.entries.insert(channel, fresh).is_none() {
        state.order.push_back(channel);
    }
    while state.order.len() > KEPT {
        if let Some(old) = state.order.pop_front() {
            state.entries.remove(&old);
        }
    }
    ask(channel, generation);
    None
}

pub fn answer(channel: u64, generation: u64, rendered: Rendered, known: bool) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    state.waiting = state.waiting.saturating_sub(1);
    if let Some(entry) = state.entries.get_mut(&channel) {
        if entry.generation == generation {
            entry.rendered = Some(Arc::new(rendered));
            entry.retry = (!known).then(|| Instant::now() + RETRY);
        }
    }
}

// None asks again for every channel.
pub fn refresh(channel: Option<u64>) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    match channel {
        Some(channel) => {
            state.entries.remove(&channel);
        }
        None => {
            state.generation += 1;
            state.entries.clear();
            state.order.clear();
        }
    }
}

// The recipient of a DM, which renderMember is asked about.
pub fn recipient(context: &Value) -> Option<u64> {
    let channel = &context["channel"];
    if channel["type"].as_u64() != Some(1) {
        return None;
    }
    let id = channel["recipient_ids"][0]
        .as_str()
        .or_else(|| channel["recipients"][0]["id"].as_str())?;
    id.parse().ok()
}

// The channel in the gateway's raw shape, only its id when the state copy does not know it.
pub fn context(id: u64) -> (Value, bool) {
    let found = stores::query("channel", &[json!(id.to_string())])
        .ok()
        .filter(Value::is_object);
    let known = found.is_some();
    let channel = found.unwrap_or_else(|| json!({ "id": id.to_string() }));
    let guild = channel["guild_id"].clone();
    (
        json!({ "channel": channel, "channelId": id.to_string(), "guildId": guild }),
        known,
    )
}

pub fn parse(answer: &Value, into: &mut Rendered) {
    let text = |value: &Value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|text| {
                !text.is_empty() && text.chars().count() <= TEXT_LIMIT && !text.chars().any(char::is_control)
            })
            .map(str::to_owned)
    };
    into.hidden |= answer["hidden"].as_bool() == Some(true);
    if into.name.is_none() {
        into.name = text(&answer["name"]);
    }
    into.decorations.extend(
        answer["decorations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|decoration| {
                Some(Decoration {
                    text: text(&decoration["text"])?,
                    color: decoration["color"].as_str().and_then(color),
                    tooltip: text(&decoration["tooltip"]),
                })
            }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_asked_once_kept_and_asked_again_after_a_refresh() {
        let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        connect(|_, _| {});
        set_renderers(1);
        assert_eq!(rendered(41, false), None);
        assert_eq!(rendered(41, false), None);
        let hidden = Rendered {
            hidden: true,
            ..Rendered::default()
        };
        answer(41, generation(), hidden, true);
        assert!(rendered(41, false).unwrap().hidden);
        refresh(Some(41));
        assert_eq!(rendered(41, false), None);
        set_renderers(0);
        assert_eq!(rendered(41, false), None);
        set_member_renderers(1);
        assert_eq!(rendered(41, false), None);
        assert_eq!(rendered(41, true), None);
        assert!(active(true));
        set_member_renderers(0);
    }

    #[test]
    fn a_dm_names_its_recipient() {
        let dm = json!({ "channel": { "id": "5", "type": 1, "recipient_ids": ["7"] } });
        assert_eq!(recipient(&dm), Some(7));
        let group = json!({ "channel": { "id": "5", "type": 3, "recipient_ids": ["7", "8"] } });
        assert_eq!(recipient(&group), None);
    }

    #[test]
    fn answers_merge_and_name_the_row() {
        let mut rendered = Rendered::default();
        parse(
            &json!({ "decorations": [{ "text": "3", "color": "#5865f2", "tooltip": "Users" }, { "text": "" }], "name": " rules " }),
            &mut rendered,
        );
        parse(
            &json!({ "decorations": [{ "text": "a\nb" }, { "text": "x" }], "hidden": true, "name": "other" }),
            &mut rendered,
        );
        assert!(rendered.hidden);
        assert_eq!(rendered.name.as_deref(), Some("rules"));
        assert_eq!(rendered.decorations.len(), 2);
        assert_eq!(rendered.decorations[0].tooltip.as_deref(), Some("Users"));
        assert!(rendered.decorations[0].color.is_some());
        assert_eq!(rendered.name("general").as_deref(), Some("rules 3 x"));
        assert_eq!(Rendered::default().name("general"), None);
        let decorated = Rendered {
            decorations: vec![Decoration {
                text: "3".to_owned(),
                color: None,
                tooltip: None,
            }],
            ..Rendered::default()
        };
        assert_eq!(decorated.name("general").as_deref(), Some("general 3"));
    }
}
