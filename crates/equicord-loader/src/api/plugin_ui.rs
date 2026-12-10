use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::api::settings_model::{big_int, hex_color, keybind, Kind};
use crate::components::gpui::ModalSize;
use crate::utils::sync::lock;

const MOST_PARTS: usize = 64;
const MOST_LINES: usize = 500;
const MOST_BUTTONS: usize = 4;
const LOG_HEIGHT: f32 = 300.0;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Flags {
    pub hidden: bool,
    pub disabled: bool,
    pub error: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Ask {
    Click {
        plugin: String,
        key: String,
    },
    Validate {
        plugin: String,
        key: String,
        value: Value,
    },
    // A modal part changed to value, or was clicked when value is None.
    Part {
        plugin: String,
        id: u32,
        index: usize,
        value: Option<Value>,
    },
    Button {
        plugin: String,
        id: u32,
        index: usize,
    },
    Closed {
        plugin: String,
        id: u32,
    },
}

impl Ask {
    pub fn plugin(&self) -> &str {
        match self {
            Ask::Click { plugin, .. }
            | Ask::Validate { plugin, .. }
            | Ask::Part { plugin, .. }
            | Ask::Button { plugin, .. }
            | Ask::Closed { plugin, .. } => plugin,
        }
    }

    pub fn json(&self) -> Value {
        let short = |plugin: &str, key: &str| {
            key.strip_prefix(&format!("plugins.{plugin}."))
                .unwrap_or(key)
                .to_owned()
        };
        match self {
            Ask::Click { plugin, key } => json!({ "kind": "click", "key": short(plugin, key) }),
            Ask::Validate { plugin, key, value } => {
                json!({ "kind": "validate", "key": short(plugin, key), "value": value })
            }
            Ask::Part { id, index, value, .. } => json!({ "kind": "part", "id": id, "index": index, "value": value }),
            Ask::Button { id, index, .. } => json!({ "kind": "button", "id": id, "index": index }),
            Ask::Closed { id, .. } => json!({ "kind": "closed", "id": id }),
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Field {
        kind: Kind,
        label: String,
        description: String,
        placeholder: String,
        value: Value,
        disabled: bool,
        error: Option<String>,
    },
    Log {
        lines: Vec<String>,
        height: f32,
    },
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub struct Footer {
    pub label: String,
    pub danger: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub struct Modal {
    pub plugin: String,
    pub id: u32,
    pub title: String,
    pub size: ModalSize,
    pub parts: Vec<Part>,
    pub buttons: Vec<Footer>,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, PartialEq)]
pub enum Shown {
    Redraw,
    Open,
    Close,
}

static ASK: OnceLock<fn(Ask)> = OnceLock::new();
static SHOW: OnceLock<fn(Shown) -> Result<(), String>> = OnceLock::new();
static FLAGS: Mutex<BTreeMap<String, Flags>> = Mutex::new(BTreeMap::new());
static MODAL: Mutex<Option<Modal>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(1);

pub fn connect(ask: fn(Ask)) {
    let _ = ASK.set(ask);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn connect_view(show: fn(Shown) -> Result<(), String>) {
    let _ = SHOW.set(show);
}

pub fn ask(ask: Ask) {
    if let Some(send) = ASK.get() {
        send(ask);
    }
}

fn show(shown: Shown) -> Result<(), String> {
    SHOW.get()
        .ok_or_else(|| "plugin modals are not available on this build".to_owned())
        .and_then(|show| show(shown))
}

pub fn flags(key: &str) -> Flags {
    lock(&FLAGS).get(key).cloned().unwrap_or_default()
}

// The plugin's answer for each of its keys: { key: { hidden, disabled } }. Errors stay.
pub fn set_flags(plugin: &str, answer: &Value) {
    let prefix = format!("plugins.{plugin}.");
    let mut flags = lock(&FLAGS);
    for (key, entry) in flags.iter_mut().filter(|(key, _)| key.starts_with(&prefix)) {
        let short = &key[prefix.len()..];
        entry.hidden = answer[short]["hidden"] == true;
        entry.disabled = answer[short]["disabled"] == true;
    }
    for (short, given) in answer.as_object().into_iter().flatten() {
        let entry = flags.entry(format!("{prefix}{short}")).or_default();
        entry.hidden = given["hidden"] == true;
        entry.disabled = given["disabled"] == true;
    }
    drop(flags);
    let _ = show(Shown::Redraw);
}

pub fn set_error(key: &str, error: Option<String>) {
    let mut flags = lock(&FLAGS);
    let entry = flags.entry(key.to_owned()).or_default();
    if entry.error == error {
        return;
    }
    entry.error = error;
    drop(flags);
    let _ = show(Shown::Redraw);
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub fn kind(part: &Value) -> Result<Kind, String> {
    Ok(match part["type"].as_str().unwrap_or_default() {
        "string" | "number" | "boolean" | "select" | "slider" => Kind::Plain,
        "bigint" => Kind::BigInt,
        "custom" => Kind::Custom,
        "textarea" => Kind::Textarea,
        "color" => Kind::Color,
        "keybind" => Kind::Keybind,
        "list" => Kind::List,
        "keyvalue" => Kind::KeyValue {
            value_placeholder: crate::components::gpui::intern(text(&part["valuePlaceholder"])),
        },
        "button" => Kind::Button {
            label: crate::components::gpui::intern(text(&part["label"])),
            danger: part["danger"] == true,
        },
        "info" => Kind::Info {
            color: part["color"]
                .as_str()
                .map(|color| crate::components::gpui::intern(color.to_owned())),
        },
        other => return Err(format!("unknown type {other:?}")),
    })
}

fn default_value(kind: Kind) -> Value {
    match kind {
        Kind::List | Kind::KeyValue { .. } => json!([]),
        Kind::Plain | Kind::Textarea | Kind::Color | Kind::Keybind | Kind::BigInt => json!(""),
        Kind::Custom | Kind::Button { .. } | Kind::Info { .. } => Value::Null,
    }
}

pub fn parse(plugin: &str, id: u32, spec: &Value) -> Result<Modal, String> {
    let given = spec["body"].as_array().map_or(&[][..], Vec::as_slice);
    if given.len() > MOST_PARTS {
        return Err(format!("a modal shows at most {MOST_PARTS} parts"));
    }
    let mut parts = Vec::new();
    for part in given {
        if part["type"] == "log" {
            let mut lines: Vec<String> = part["lines"].as_array().into_iter().flatten().map(text).collect();
            lines.drain(..lines.len().saturating_sub(MOST_LINES));
            let height = part["height"]
                .as_f64()
                .filter(|height| *height >= 40.0)
                .unwrap_or(LOG_HEIGHT as f64);
            parts.push(Part::Log {
                lines,
                height: height.min(800.0) as f32,
            });
            continue;
        }
        let kind = match part["type"].as_str() {
            Some("string" | "textarea" | "color" | "keybind" | "list" | "keyvalue" | "button" | "info") => kind(part)?,
            _ => return Err(format!("a modal can't show a part of type {}", part["type"])),
        };
        let value = match &part["value"] {
            Value::Null => default_value(kind),
            value => value.clone(),
        };
        parts.push(Part::Field {
            kind,
            label: text(&part["title"]),
            description: text(&part["description"]),
            placeholder: text(&part["placeholder"]),
            value,
            disabled: part["disabled"] == true,
            error: part["error"].as_str().map(str::to_owned),
        });
    }
    let buttons: Vec<Footer> = spec["buttons"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|button| Footer {
            label: text(&button["label"]),
            danger: button["danger"] == true,
        })
        .collect();
    if buttons.len() > MOST_BUTTONS {
        return Err(format!("a modal has at most {MOST_BUTTONS} buttons"));
    }
    let size = match spec["size"].as_str() {
        None | Some("large") => ModalSize::Large,
        Some("medium") => ModalSize::Medium,
        Some("small") => ModalSize::Small,
        Some(other) => return Err(format!("a modal's size is small, medium or large, not {other:?}")),
    };
    Ok(Modal {
        plugin: plugin.to_owned(),
        id,
        title: text(&spec["title"]),
        size,
        parts,
        buttons,
    })
}

pub fn open(plugin: &str, spec: &Value) -> Result<u32, String> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let modal = parse(plugin, id, spec)?;
    if let Err(err) = show(Shown::Open) {
        return Err(format!("the modal could not be opened: {err}"));
    }
    if let Some(old) = lock(&MODAL).replace(modal) {
        ask(Ask::Closed {
            plugin: old.plugin,
            id: old.id,
        });
    }
    Ok(id)
}

pub fn update(plugin: &str, id: u32, spec: &Value) -> Result<(), String> {
    let modal = parse(plugin, id, spec)?;
    let mut shown = lock(&MODAL);
    let Some(current) = shown
        .as_mut()
        .filter(|current| current.id == id && current.plugin == plugin)
    else {
        return Ok(());
    };
    *current = modal;
    drop(shown);
    let _ = show(Shown::Redraw);
    Ok(())
}

pub fn close(plugin: &str, id: u32) {
    let mut shown = lock(&MODAL);
    if shown
        .as_ref()
        .is_some_and(|current| current.id == id && current.plugin == plugin)
    {
        *shown = None;
        drop(shown);
        let _ = show(Shown::Close);
    }
}

pub fn release(plugin: &str) {
    if let Some(id) = lock(&MODAL)
        .as_ref()
        .filter(|modal| modal.plugin == plugin)
        .map(|modal| modal.id)
    {
        close(plugin, id);
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn modal() -> Option<Modal> {
    lock(&MODAL).clone()
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn closed() {
    if let Some(old) = lock(&MODAL).take() {
        ask(Ask::Closed {
            plugin: old.plugin,
            id: old.id,
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn change(index: usize, value: impl FnOnce(Kind, &Value) -> Option<Value>) {
    let mut shown = lock(&MODAL);
    let Some(modal) = shown.as_mut() else {
        return;
    };
    let Some(Part::Field {
        kind, value: current, ..
    }) = modal.parts.get_mut(index)
    else {
        return;
    };
    let Some(next) = value(*kind, current).filter(|next| next != current) else {
        return;
    };
    *current = next.clone();
    let (plugin, id) = (modal.plugin.clone(), modal.id);
    drop(shown);
    ask(Ask::Part {
        plugin,
        id,
        index,
        value: Some(next),
    });
    let _ = show(Shown::Redraw);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn click(index: usize) {
    let Some((plugin, id)) = lock(&MODAL).as_ref().map(|modal| (modal.plugin.clone(), modal.id)) else {
        return;
    };
    ask(Ask::Part {
        plugin,
        id,
        index,
        value: None,
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn press(index: usize) {
    let Some((plugin, id)) = lock(&MODAL).as_ref().map(|modal| (modal.plugin.clone(), modal.id)) else {
        return;
    };
    ask(Ask::Button { plugin, id, index });
}

// The value after the user typed text into part of a field: "" for the field itself,
// "2" for a list row, "2.key" or "2.value" for a key and value row.
pub fn edited(kind: Kind, current: &Value, part: &str, text: &str) -> Option<Value> {
    let row = |rows: &Value, at: &str| Some((rows.as_array()?.clone(), at.parse::<usize>().ok()?));
    match kind {
        Kind::Plain | Kind::Textarea => Some(Value::from(text)),
        Kind::BigInt => big_int(text).map(Value::from),
        Kind::Color => match text.trim() {
            "" => Some(Value::from("")),
            color if hex_color(color) => Some(Value::from(format!(
                "#{}",
                color.trim_start_matches('#').to_lowercase()
            ))),
            _ => None,
        },
        Kind::Keybind => match text.trim() {
            "" => Some(Value::from("")),
            combo => keybind(combo).map(Value::from),
        },
        Kind::List => {
            let (mut items, at) = row(current, part)?;
            *items.get_mut(at)? = Value::from(text);
            Some(Value::Array(items))
        }
        Kind::KeyValue { .. } => {
            let (at, column) = part.split_once('.')?;
            let column = ["key", "value"].iter().position(|name| *name == column)?;
            let (mut rows, at) = row(current, at)?;
            *rows.get_mut(at)?.get_mut(column)? = Value::from(text);
            Some(Value::Array(rows))
        }
        Kind::Custom | Kind::Button { .. } | Kind::Info { .. } => None,
    }
}

// The value after a list's "add" or a row's remove button ("2") was pressed.
pub fn pressed(kind: Kind, current: &Value, part: &str) -> Option<Value> {
    let mut rows = current.as_array().cloned().unwrap_or_default();
    match (kind, part) {
        (Kind::List, "add") => rows.push(Value::from("")),
        (Kind::KeyValue { .. }, "add") => rows.push(json!(["", ""])),
        (Kind::List | Kind::KeyValue { .. }, at) => {
            let at = at.parse::<usize>().ok().filter(|at| *at < rows.len())?;
            rows.remove(at);
        }
        _ => return None,
    }
    Some(Value::Array(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_modal_spec_is_read_into_parts_with_defaults() {
        let spec = json!({
            "title": "Log",
            "body": [
                { "type": "info", "description": "Careful.", "color": "#f00" },
                { "type": "list", "placeholder": "Word" },
                { "type": "keyvalue", "value": [["a", "b"]], "valuePlaceholder": "Value" },
                { "type": "log", "lines": ["one", "two"] },
            ],
            "buttons": [{ "label": "Done" }],
        });
        let modal = parse("TestModal", 7, &spec).unwrap();
        assert_eq!(modal.title, "Log");
        assert_eq!(modal.size, ModalSize::Large);
        assert_eq!(modal.parts.len(), 4);
        let Part::Field {
            kind,
            value,
            placeholder,
            ..
        } = &modal.parts[1]
        else {
            panic!("not a field");
        };
        assert_eq!((*kind, value, placeholder.as_str()), (Kind::List, &json!([]), "Word"));
        assert!(matches!(
            &modal.parts[0],
            Part::Field {
                kind: Kind::Info { color: Some("#f00") },
                ..
            }
        ));
        assert_eq!(
            modal.parts[3],
            Part::Log {
                lines: vec!["one".to_owned(), "two".to_owned()],
                height: LOG_HEIGHT,
            }
        );
        assert_eq!(
            modal.buttons,
            [Footer {
                label: "Done".to_owned(),
                danger: false
            }]
        );
    }

    #[test]
    fn a_modal_spec_with_an_unknown_part_or_too_much_is_refused() {
        assert!(parse("TestModal", 1, &json!({ "body": [{ "type": "video" }] })).is_err());
        assert!(parse("TestModal", 1, &json!({ "size": "huge" })).is_err());
        let parts: Vec<Value> = (0..=MOST_PARTS).map(|_| json!({ "type": "info" })).collect();
        assert!(parse("TestModal", 1, &json!({ "body": parts })).is_err());
        let lines: Vec<String> = (0..MOST_LINES + 5).map(|line| line.to_string()).collect();
        let modal = parse("TestModal", 1, &json!({ "body": [{ "type": "log", "lines": lines }] })).unwrap();
        let Part::Log { lines, .. } = &modal.parts[0] else {
            panic!("not a log");
        };
        assert_eq!((lines.len(), lines[0].as_str()), (MOST_LINES, "5"));
    }

    #[test]
    fn typed_text_becomes_the_value_its_kind_stores_or_nothing() {
        let pairs = Kind::KeyValue { value_placeholder: "" };
        assert_eq!(edited(Kind::BigInt, &json!(""), "", " -007 "), Some(json!("-7")));
        assert_eq!(edited(Kind::BigInt, &json!(""), "", "1.5"), None);
        assert_eq!(edited(Kind::Color, &json!(""), "", "5865F2"), Some(json!("#5865f2")));
        assert_eq!(edited(Kind::Color, &json!(""), "", "#12345"), None);
        assert_eq!(edited(Kind::Color, &json!("#fff"), "", " "), Some(json!("")));
        assert_eq!(
            edited(Kind::Keybind, &json!(""), "", "Shift + Ctrl + K"),
            Some(json!("ctrl+shift+k"))
        );
        assert_eq!(edited(Kind::Keybind, &json!(""), "", "ctrl+"), None);
        assert_eq!(
            edited(Kind::List, &json!(["a", "b"]), "1", "c"),
            Some(json!(["a", "c"]))
        );
        assert_eq!(edited(Kind::List, &json!(["a"]), "1", "c"), None);
        assert_eq!(
            edited(pairs, &json!([["a", "b"]]), "0.value", "c"),
            Some(json!([["a", "c"]]))
        );
        assert_eq!(edited(pairs, &json!([["a", "b"]]), "0.other", "c"), None);
        assert_eq!(edited(Kind::Info { color: None }, &Value::Null, "", "c"), None);
    }

    #[test]
    fn rows_are_added_at_the_end_and_removed_by_index() {
        let pairs = Kind::KeyValue { value_placeholder: "" };
        assert_eq!(pressed(Kind::List, &json!(["a"]), "add"), Some(json!(["a", ""])));
        assert_eq!(pressed(pairs, &json!([]), "add"), Some(json!([["", ""]])));
        assert_eq!(pressed(Kind::List, &json!(["a", "b"]), "0"), Some(json!(["b"])));
        assert_eq!(pressed(Kind::List, &json!(["a"]), "1"), None);
        assert_eq!(pressed(Kind::Plain, &json!(""), "add"), None);
    }

    #[test]
    fn setting_keys_reach_the_plugin_without_its_prefix() {
        let ask = Ask::Validate {
            plugin: "Test".to_owned(),
            key: "plugins.Test.words".to_owned(),
            value: json!(["a"]),
        };
        assert_eq!(
            ask.json(),
            json!({ "kind": "validate", "key": "words", "value": ["a"] })
        );
    }
}
