// The badges plugins draw over the guild icons of the server list. The tile hook runs on the UI
// thread every frame, so it only reads answers kept here. A guild without an answer is asked on
// the JS thread once and shows the answer from the next frame on.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::api::message_render::color;
use crate::api::stores;

const KEPT: usize = 1024;
const WAITING: usize = 128;
const TEXT_LIMIT: usize = 100;
// A guild the state copy did not know yet is asked again after this, as the gateway may have sent it since.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
pub struct Badge {
    pub text: String,
    pub color: Option<[f32; 4]>,
}

struct Entry {
    generation: u64,
    badge: Option<Arc<Option<Badge>>>,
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
static ASK: OnceLock<fn(u64, u64)> = OnceLock::new();
// Tests that turn renderers on or off take turns.
#[cfg(test)]
pub static SERIAL: Mutex<()> = Mutex::new(());

pub fn connect(ask: fn(u64, u64)) {
    let _ = ASK.set(ask);
}

pub fn set_renderers(count: usize) {
    RENDERERS.store(count, Ordering::Relaxed);
    refresh(None);
}

pub fn active() -> bool {
    RENDERERS.load(Ordering::Relaxed) > 0
}

#[cfg(test)]
pub fn generation() -> u64 {
    STATE
        .lock()
        .map_or(0, |mut state| state.get_or_insert_default().generation)
}

pub fn badge(guild: u64) -> Option<Arc<Option<Badge>>> {
    if !active() {
        return None;
    }
    let ask = *ASK.get()?;
    let mut state = STATE.try_lock().ok()?;
    let state = state.get_or_insert_default();
    let generation = state.generation;
    if let Some(entry) = state.entries.get(&guild) {
        if entry.generation == generation && entry.retry.is_none_or(|at| Instant::now() < at) {
            return entry.badge.clone();
        }
    }
    if state.waiting >= WAITING {
        return None;
    }
    state.waiting += 1;
    let fresh = Entry {
        generation,
        badge: None,
        retry: None,
    };
    if state.entries.insert(guild, fresh).is_none() {
        state.order.push_back(guild);
    }
    while state.order.len() > KEPT {
        if let Some(old) = state.order.pop_front() {
            state.entries.remove(&old);
        }
    }
    ask(guild, generation);
    None
}

pub fn answer(guild: u64, generation: u64, badge: Option<Badge>, known: bool) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    state.waiting = state.waiting.saturating_sub(1);
    if let Some(entry) = state.entries.get_mut(&guild) {
        if entry.generation == generation {
            entry.badge = Some(Arc::new(badge));
            entry.retry = (!known).then(|| Instant::now() + RETRY);
        }
    }
}

// None asks again for every guild.
pub fn refresh(guild: Option<u64>) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    match guild {
        Some(guild) => {
            state.entries.remove(&guild);
        }
        None => {
            state.generation += 1;
            state.entries.clear();
            state.order.clear();
        }
    }
}

// The guild in the gateway's raw shape, only its id when the state copy does not know it.
pub fn context(guild: u64) -> (Value, bool) {
    stores::query("guild", &[json!(guild.to_string())])
        .ok()
        .filter(Value::is_object)
        .map_or_else(|| (json!({ "id": guild.to_string() }), false), |found| (found, true))
}

pub fn parse(answer: &Value) -> Option<Badge> {
    let text = answer["badge"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.chars().count() <= TEXT_LIMIT && !text.chars().any(char::is_control))?;
    Some(Badge {
        text: text.to_owned(),
        color: answer["badgeColor"].as_str().and_then(color),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_are_asked_once_kept_and_asked_again_after_a_refresh() {
        let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        connect(|_, _| {});
        set_renderers(1);
        assert_eq!(badge(41), None);
        assert_eq!(badge(41), None);
        let badged = Badge {
            text: "3".to_owned(),
            color: None,
        };
        answer(41, generation(), Some(badged), true);
        assert_eq!(badge(41).unwrap().as_ref().as_ref().unwrap().text, "3");
        refresh(Some(41));
        assert_eq!(badge(41), None);
        set_renderers(0);
        assert_eq!(badge(41), None);
    }

    #[test]
    fn badges_are_parsed() {
        let badge = parse(&json!({ "badge": " 3 ", "badgeColor": "#5865f2" })).unwrap();
        assert_eq!(badge.text, "3");
        assert!(badge.color.is_some());
        assert_eq!(parse(&json!({ "badge": "" })), None);
        assert_eq!(parse(&json!({ "badge": "a\nb" })), None);
        assert_eq!(parse(&json!({})), None);
    }
}
