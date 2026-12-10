// What plugins add to the messages Phoenix shows. The render hook runs on the UI
// thread every frame, so it only reads answers kept here. A message it has no
// answer for is asked on the JS thread once, and shows the answer from the next frame on.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use crate::api::stores;

const KEPT: usize = 2048;
const WAITING: usize = 64;

// What the render hook read from Phoenix's message record.
pub struct Shown {
    pub message: u64,
    pub channel: u64,
    pub author: u64,
    pub content: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Rendered {
    pub decorations: Vec<Decoration>,
    pub accessories: Vec<Accessory>,
    pub content: Option<String>,
    pub author_name: Option<String>,
    pub author_color: Option<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Position {
    Header,
    Body,
}

#[derive(Debug, PartialEq)]
pub struct Decoration {
    pub text: String,
    pub icon: Option<String>,
    pub color: Option<[f32; 4]>,
    pub click: Option<Click>,
    pub tooltip: Option<String>,
    pub position: Position,
}

#[derive(Debug, PartialEq)]
pub struct Accessory {
    pub text: String,
    pub color: Option<[f32; 4]>,
    pub buttons: Vec<Button>,
}

#[derive(Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub click: Click,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    pub plugin: String,
    pub message: u64,
    pub key: String,
}

impl Click {
    // Doubles as the GPUI element id of the button, so it is unique per message and plugin.
    pub fn id(&self) -> String {
        format!("equicord-render:{}:{}:{}", self.plugin, self.message, self.key)
    }

    pub fn parse(id: &str) -> Option<Click> {
        let mut parts = id.strip_prefix("equicord-render:")?.splitn(3, ':');
        Some(Click {
            plugin: parts.next()?.to_owned(),
            message: parts.next()?.parse().ok()?,
            key: parts.next()?.to_owned(),
        })
    }
}

struct Entry {
    generation: u64,
    stamp: u64,
    rendered: Option<Arc<Rendered>>,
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
static ASK: OnceLock<fn(Shown, u64, u64)> = OnceLock::new();
static CLICK: OnceLock<fn(Click)> = OnceLock::new();
// Tests that turn renderers on or off take turns.
#[cfg(test)]
pub static SERIAL: Mutex<()> = Mutex::new(());

pub fn connect(ask: fn(Shown, u64, u64), click: fn(Click)) {
    let _ = ASK.set(ask);
    let _ = CLICK.set(click);
}

pub fn set_renderers(count: usize) {
    RENDERERS.store(count, Ordering::Relaxed);
    refresh(None);
}

pub fn active() -> bool {
    RENDERERS.load(Ordering::Relaxed) > 0
}

// stamp changes when Phoenix's copy of the message does, such as on an edit.
pub fn rendered(message: u64, stamp: u64, shown: impl FnOnce() -> Shown) -> Option<Arc<Rendered>> {
    if !active() {
        return None;
    }
    let ask = *ASK.get()?;
    let mut state = STATE.try_lock().ok()?;
    let state = state.get_or_insert_default();
    let generation = state.generation;
    if let Some(entry) = state.entries.get(&message) {
        if entry.generation == generation && entry.stamp == stamp {
            return entry.rendered.clone();
        }
    }
    if state.waiting >= WAITING {
        return None;
    }
    state.waiting += 1;
    if state
        .entries
        .insert(
            message,
            Entry {
                generation,
                stamp,
                rendered: None,
            },
        )
        .is_none()
    {
        state.order.push_back(message);
    }
    while state.order.len() > KEPT {
        if let Some(old) = state.order.pop_front() {
            state.entries.remove(&old);
        }
    }
    ask(shown(), generation, stamp);
    None
}

pub fn answer(message: u64, generation: u64, stamp: u64, rendered: Rendered) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    state.waiting = state.waiting.saturating_sub(1);
    if let Some(entry) = state.entries.get_mut(&message) {
        if entry.generation == generation && entry.stamp == stamp {
            entry.rendered = Some(Arc::new(rendered));
        }
    }
}

// None asks again for every message.
pub fn refresh(message: Option<u64>) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    match message {
        Some(message) => {
            state.entries.remove(&message);
        }
        None => {
            state.generation += 1;
            state.entries.clear();
            state.order.clear();
        }
    }
}

pub fn click(click: Click) {
    if let Some(send) = CLICK.get() {
        send(click);
    }
}

// The message in the gateway's raw shape, from the state copy when it has it.
pub fn context(shown: &Shown) -> Value {
    let channel = shown.channel.to_string();
    let message = stores::query("message", &[json!(channel), json!(shown.message.to_string())])
        .ok()
        .filter(|found| found.is_object())
        .unwrap_or_else(|| {
            let author = stores::query("user", &[json!(shown.author.to_string())])
                .ok()
                .filter(|found| found.is_object())
                .unwrap_or_else(|| json!({ "id": shown.author.to_string() }));
            json!({
                "id": shown.message.to_string(),
                "channel_id": channel,
                "author": author,
                "content": shown.content,
            })
        });
    let guild = stores::query("channel", &[json!(channel)])
        .ok()
        .and_then(|found| found.get("guild_id").cloned())
        .unwrap_or(Value::Null);
    json!({ "message": message, "channelId": channel, "guildId": guild })
}

pub fn parse(plugin: &str, message: u64, answer: &Value, into: &mut Rendered) {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let click = |key: &Value| {
        text(key).map(|key| Click {
            plugin: plugin.to_owned(),
            message,
            key,
        })
    };
    for decoration in answer["decorations"].as_array().into_iter().flatten() {
        let Some(label) = text(&decoration["text"]) else {
            continue;
        };
        into.decorations.push(Decoration {
            text: label,
            icon: text(&decoration["icon"]).filter(|icon| icon.starts_with("icons/")),
            color: decoration["color"].as_str().and_then(color),
            click: click(&decoration["click"]),
            tooltip: text(&decoration["tooltip"]),
            position: match decoration["position"].as_str() {
                Some("header") => Position::Header,
                _ => Position::Body,
            },
        });
    }
    into.content = into.content.take().or_else(|| text(&answer["content"]));
    into.author_name = into.author_name.take().or_else(|| text(&answer["authorName"]));
    into.author_color = into
        .author_color
        .or_else(|| answer["authorColor"].as_str().and_then(color));
    for accessory in answer["accessories"].as_array().into_iter().flatten() {
        let Some(body) = text(&accessory["text"]) else {
            continue;
        };
        into.accessories.push(Accessory {
            text: body,
            color: accessory["color"].as_str().and_then(color),
            buttons: accessory["buttons"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|button| {
                    Some(Button {
                        label: text(&button["label"])?,
                        click: click(&button["click"])?,
                    })
                })
                .collect(),
        });
    }
}

// "#rgb" or "#rrggbb" as GPUI's hue, saturation, lightness and alpha, each 0 to 1.
pub fn color(css: &str) -> Option<[f32; 4]> {
    let hex = css.strip_prefix('#')?;
    let channel = |at: usize, len: usize| {
        let value = u8::from_str_radix(hex.get(at..at + len)?, 16).ok()?;
        Some(f32::from(if len == 1 { value * 17 } else { value }) / 255.0)
    };
    let [r, g, b] = match hex.len() {
        3 => [channel(0, 1)?, channel(1, 1)?, channel(2, 1)?],
        6 => [channel(0, 2)?, channel(2, 2)?, channel(4, 2)?],
        _ => return None,
    };
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let lightness = (max + min) / 2.0;
    if max == min {
        return Some([0.0, 0.0, lightness, 1.0]);
    }
    let delta = max - min;
    let saturation = delta / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    Some([hue / 6.0, saturation, lightness, 1.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_as_hsla() {
        assert_eq!(color("#ff0000"), Some([0.0, 1.0, 0.5, 1.0]));
        assert_eq!(color("#0f0"), Some([1.0 / 3.0, 1.0, 0.5, 1.0]));
        assert_eq!(color("#808080").map(|hsla| hsla[1]), Some(0.0));
        assert_eq!(color("red"), None);
        assert_eq!(color("#12345"), None);
    }

    #[test]
    fn a_click_id_names_its_plugin_message_and_key() {
        let click = Click {
            plugin: "Translate".to_owned(),
            message: 1,
            key: "a0.1".to_owned(),
        };
        assert_eq!(click.id(), "equicord-render:Translate:1:a0.1");
        assert_eq!(Click::parse(&click.id()), Some(click));
        assert_eq!(Click::parse("equicord-render:Translate:x:a0"), None);
    }

    #[test]
    fn answers_keep_only_entries_with_text() {
        let mut rendered = Rendered::default();
        let answer = json!({
            "content": "Hallo",
            "authorName": "thororen",
            "decorations": [
                { "text": "BOT", "color": "#5865f2", "click": "d0", "tooltip": "A bot" },
                { "icon": "icons/Star.svg" },
                { "text": "(she/her)", "position": "header" },
            ],
            "accessories": [{ "text": "Translated", "buttons": [{ "label": "Undo", "click": "a0.0" }, { "label": "No click" }] }],
        });
        parse("Translate", 1, &answer, &mut rendered);
        assert_eq!(rendered.content.as_deref(), Some("Hallo"));
        assert_eq!(rendered.author_name.as_deref(), Some("thororen"));
        assert_eq!(rendered.decorations.len(), 2);
        assert_eq!(rendered.decorations[0].tooltip.as_deref(), Some("A bot"));
        assert_eq!(
            rendered
                .decorations
                .iter()
                .map(|decoration| decoration.position)
                .collect::<Vec<_>>(),
            [Position::Body, Position::Header]
        );
        assert_eq!(
            rendered.decorations[0].click.as_ref().map(|click| click.key.as_str()),
            Some("d0")
        );
        assert_eq!(rendered.accessories[0].buttons.len(), 1);
        assert_eq!(
            rendered.accessories[0].buttons[0].click.id(),
            "equicord-render:Translate:1:a0.0"
        );
    }

    #[test]
    fn a_message_is_asked_once_until_refreshed() {
        let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        static ASKED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
        connect(
            |shown, _, stamp| ASKED.lock().unwrap().push((shown.message, stamp)),
            |_| {},
        );
        let shown = || Shown {
            message: 7,
            channel: 1,
            author: 848339671629299742,
            content: "hi".to_owned(),
        };
        set_renderers(1);
        assert_eq!(rendered(7, 1, shown), None);
        assert_eq!(rendered(7, 1, shown), None);
        assert_eq!(ASKED.lock().unwrap().len(), 1);
        let generation = STATE.lock().unwrap().as_ref().unwrap().generation;
        answer(7, generation, 1, Rendered::default());
        assert_eq!(rendered(7, 1, shown).as_deref(), Some(&Rendered::default()));
        assert_eq!(rendered(7, 2, shown), None);
        refresh(Some(7));
        assert_eq!(rendered(7, 2, shown), None);
        assert_eq!(*ASKED.lock().unwrap(), [(7, 1), (7, 2), (7, 2)]);
        set_renderers(0);
        assert_eq!(rendered(7, 2, shown), None);
        assert_eq!(ASKED.lock().unwrap().len(), 3);
    }
}
