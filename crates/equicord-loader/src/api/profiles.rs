// What plugins add to user profiles and member list rows. The hooks run on the UI thread every
// frame, so they only read answers kept here. A user they have no answer for is asked on the JS
// thread once, and shows the answer from the next frame on.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use crate::api::message_render::color;
use crate::api::stores;

const KEPT: usize = 1024;
const WAITING: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Profile,
    Member,
}

impl Surface {
    pub fn name(self) -> &'static str {
        match self {
            Surface::Profile => "profile",
            Surface::Member => "member",
        }
    }
}

// What the hook knows about the user it draws. 0 is no guild.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shown {
    pub surface: Surface,
    pub user: u64,
    pub guild: u64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Rendered {
    pub sections: Vec<Section>,
    pub badges: Vec<Badge>,
    // Text after the name in the member list.
    pub decorations: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct Section {
    pub title: Option<String>,
    pub lines: Vec<(String, Option<[f32; 4]>)>,
    pub buttons: Vec<(String, Click)>,
}

#[derive(Debug, PartialEq)]
pub struct Badge {
    pub text: Option<String>,
    pub icon: Option<String>,
    pub image: Option<String>,
    pub color: Option<[f32; 4]>,
    pub tooltip: Option<String>,
    pub click: Option<Click>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    pub plugin: String,
    pub surface: Surface,
    pub user: u64,
    pub key: String,
}

impl Click {
    // Doubles as the GPUI element id of the button, so it is unique per user and plugin.
    pub fn id(&self) -> String {
        format!(
            "equicord-{}:{}:{}:{}",
            self.surface.name(),
            self.plugin,
            self.user,
            self.key
        )
    }

    pub fn parse(id: &str) -> Option<Click> {
        let (surface, rest) = id.strip_prefix("equicord-")?.split_once(':')?;
        let surface = [Surface::Profile, Surface::Member]
            .into_iter()
            .find(|known| known.name() == surface)?;
        let mut parts = rest.splitn(3, ':');
        Some(Click {
            plugin: parts.next()?.to_owned(),
            surface,
            user: parts.next()?.parse().ok()?,
            key: parts.next()?.to_owned(),
        })
    }
}

struct Entry {
    generation: u64,
    rendered: Option<Arc<Rendered>>,
}

#[derive(Default)]
struct State {
    generation: u64,
    entries: HashMap<Shown, Entry>,
    order: VecDeque<Shown>,
    waiting: usize,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static RENDERERS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static ASK: OnceLock<fn(Shown, u64)> = OnceLock::new();
static CLICK: OnceLock<fn(Click)> = OnceLock::new();
#[cfg(test)]
pub static SERIAL: Mutex<()> = Mutex::new(());

pub fn connect(ask: fn(Shown, u64), click: fn(Click)) {
    let _ = ASK.set(ask);
    let _ = CLICK.set(click);
}

pub fn set_renderers(surface: Surface, count: usize) {
    RENDERERS[surface as usize].store(count, Ordering::Relaxed);
    refresh(None);
}

pub fn active(surface: Surface) -> bool {
    RENDERERS[surface as usize].load(Ordering::Relaxed) > 0
}

pub fn rendered(shown: Shown) -> Option<Arc<Rendered>> {
    if !active(shown.surface) {
        return None;
    }
    let ask = *ASK.get()?;
    let mut state = STATE.try_lock().ok()?;
    let state = state.get_or_insert_default();
    let generation = state.generation;
    if let Some(entry) = state.entries.get(&shown) {
        if entry.generation == generation {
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
    };
    if state.entries.insert(shown, fresh).is_none() {
        state.order.push_back(shown);
    }
    while state.order.len() > KEPT {
        if let Some(old) = state.order.pop_front() {
            state.entries.remove(&old);
        }
    }
    ask(shown, generation);
    None
}

pub fn answer(shown: Shown, generation: u64, rendered: Rendered) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    state.waiting = state.waiting.saturating_sub(1);
    if let Some(entry) = state.entries.get_mut(&shown) {
        if entry.generation == generation {
            entry.rendered = Some(Arc::new(rendered));
        }
    }
}

// None asks again for every user.
pub fn refresh(user: Option<u64>) {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    let state = state.get_or_insert_default();
    match user {
        Some(user) => state.entries.retain(|shown, _| shown.user != user),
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

// The user in the gateway's raw shape, from the state copy when it has it, and where it is shown.
pub fn context(shown: &Shown) -> Value {
    let id = |value: u64| (value != 0).then(|| value.to_string());
    let user = stores::query("user", &[json!(shown.user.to_string())])
        .ok()
        .filter(|found| found.is_object())
        .unwrap_or_else(|| json!({ "id": shown.user.to_string() }));
    let member = id(shown.guild)
        .and_then(|guild| stores::query("member", &[json!(guild), json!(shown.user.to_string())]).ok())
        .filter(|found| found.is_object());
    json!({
        "surface": shown.surface.name(),
        "user": user,
        "userId": shown.user.to_string(),
        "guildId": id(shown.guild),
        "member": member,
    })
}

pub fn parse(plugin: &str, shown: &Shown, answer: &Value, into: &mut Rendered) {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let click = |key: &Value| {
        text(key).map(|key| Click {
            plugin: plugin.to_owned(),
            surface: shown.surface,
            user: shown.user,
            key,
        })
    };
    let badge = |badge: &Value| {
        let found = Badge {
            text: text(&badge["text"]).filter(|text| !text.is_empty()),
            icon: text(&badge["icon"]).filter(|icon| icon.starts_with("icons/")),
            image: text(&badge["image"]).filter(|image| image.starts_with("https://")),
            color: badge["color"].as_str().and_then(color),
            tooltip: text(&badge["tooltip"]),
            click: click(&badge["click"]),
        };
        (found.text.is_some() || found.icon.is_some() || found.image.is_some()).then_some(found)
    };
    for section in answer["sections"].as_array().into_iter().flatten() {
        let lines: Vec<_> = section["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|line| Some((text(&line["text"])?, line["color"].as_str().and_then(color))))
            .collect();
        let buttons: Vec<_> = section["buttons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|button| Some((text(&button["label"])?, click(&button["click"])?)))
            .collect();
        let title = text(&section["title"]);
        if title.is_none() && lines.is_empty() && buttons.is_empty() {
            continue;
        }
        into.sections.push(Section { title, lines, buttons });
    }
    into.badges
        .extend(answer["badges"].as_array().into_iter().flatten().filter_map(badge));
    into.decorations.extend(
        answer["decorations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|decoration| text(&decoration["text"]).filter(|text| !text.is_empty())),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(user: u64) -> Shown {
        Shown {
            surface: Surface::Profile,
            user,
            guild: 0,
        }
    }

    #[test]
    fn a_click_id_names_its_surface_plugin_user_and_key() {
        let click = Click {
            plugin: "Timezones".to_owned(),
            surface: Surface::Member,
            user: 390884143749136386,
            key: "s0.1".to_owned(),
        };
        assert_eq!(click.id(), "equicord-member:Timezones:390884143749136386:s0.1");
        assert_eq!(Click::parse(&click.id()), Some(click));
        assert_eq!(Click::parse("equicord-render:Timezones:1:s0"), None);
        assert_eq!(Click::parse("equicord-profile:Timezones:x:s0"), None);
    }

    #[test]
    fn answers_keep_only_entries_with_something_to_show() {
        let mut rendered = Rendered::default();
        let answer = json!({
            "sections": [
                { "title": "Local time", "lines": [{ "text": "12:00", "color": "#fff" }, { "color": "#fff" }], "buttons": [{ "label": "Copy", "click": "s0.0" }, { "label": "No click" }] },
                {},
            ],
            "badges": [
                { "image": "https://cdn.example/badge.png", "tooltip": "Donor", "click": "b0" },
                { "image": "http://cdn.example/badge.png" },
                { "icon": "icons/Star.svg" },
            ],
            "decorations": [{ "text": "BOT", "color": "#5865f2" }, { "text": "" }],
        });
        parse("Timezones", &shown(1), &answer, &mut rendered);
        assert_eq!(rendered.sections.len(), 1);
        assert_eq!(
            rendered.sections[0].lines,
            [("12:00".to_owned(), Some([0.0, 0.0, 1.0, 1.0]))]
        );
        assert_eq!(rendered.sections[0].buttons.len(), 1);
        assert_eq!(
            rendered.sections[0].buttons[0].1.id(),
            "equicord-profile:Timezones:1:s0.0"
        );
        assert_eq!(rendered.badges.len(), 2);
        assert_eq!(
            rendered.badges[0].click.as_ref().map(|click| click.key.as_str()),
            Some("b0")
        );
        assert_eq!(rendered.decorations, ["BOT"]);
    }

    #[test]
    fn a_user_is_asked_once_until_refreshed() {
        let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        static ASKED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
        connect(|shown, _| ASKED.lock().unwrap().push(shown.user), |_| {});
        set_renderers(Surface::Profile, 1);
        assert_eq!(rendered(shown(7)), None);
        assert_eq!(rendered(shown(7)), None);
        assert_eq!(*ASKED.lock().unwrap(), [7]);
        let generation = STATE.lock().unwrap().as_ref().unwrap().generation;
        answer(shown(7), generation, Rendered::default());
        assert_eq!(rendered(shown(7)).as_deref(), Some(&Rendered::default()));
        assert_eq!(
            rendered(Shown {
                surface: Surface::Member,
                ..shown(7)
            }),
            None
        );
        refresh(Some(7));
        assert_eq!(rendered(shown(7)), None);
        assert_eq!(*ASKED.lock().unwrap(), [7, 7]);
        set_renderers(Surface::Profile, 0);
        assert_eq!(rendered(shown(7)), None);
        assert_eq!(ASKED.lock().unwrap().len(), 2);
    }
}
