use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;

use serde_json::json;

use crate::api::gateway;
use crate::utils::sync::lock;

pub const PRESS_EVENT: &str = "equicord:keybind";
pub const KEY_EVENT: &str = "equicord:key";
const MOST: usize = 64;
const KEY_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl Modifiers {
    fn bits(self) -> u8 {
        u8::from(self.ctrl) | u8::from(self.alt) << 1 | u8::from(self.shift) << 2 | u8::from(self.meta) << 3
    }

    fn from_bits(bits: u8) -> Modifiers {
        Modifiers {
            ctrl: bits & 1 != 0,
            alt: bits & 2 != 0,
            shift: bits & 4 != 0,
            meta: bits & 8 != 0,
        }
    }
}

#[derive(Debug, PartialEq)]
struct Combo {
    key: String,
    modifiers: Modifiers,
}

struct Binding {
    id: u32,
    owner: String,
    combo: Combo,
    prevent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Down { repeat: bool },
    Up,
}

static BINDINGS: Mutex<Vec<Binding>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(1);
static HELD: AtomicU8 = AtomicU8::new(0);

// "ctrl+shift+k" in GPUI's key names, which are lowercase.
fn parse(keys: &str) -> Result<Combo, String> {
    let mut modifiers = Modifiers::default();
    let mut key = None;
    let lowered = keys.trim().to_lowercase();
    let parts: Vec<&str> = match lowered.strip_suffix("++") {
        Some(rest) => rest.split('+').chain(["+"]).collect(),
        None => lowered.split('+').collect(),
    };
    for part in parts {
        let part = part.trim();
        match part {
            "ctrl" | "control" => modifiers.ctrl = true,
            "alt" | "option" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "meta" | "cmd" | "command" | "super" | "win" => modifiers.meta = true,
            _ if key.is_some() => return Err(format!("{keys:?} names more than one key")),
            "" => return Err(format!("{keys:?} has an empty key")),
            _ if part.chars().count() > KEY_LIMIT || part.chars().any(char::is_whitespace) => {
                return Err(format!("{part:?} is not a key name"))
            }
            _ => {
                key = Some(match part {
                    "esc" => "escape",
                    "return" => "enter",
                    "del" => "delete",
                    "spacebar" => "space",
                    "plus" => "+",
                    "arrowup" => "up",
                    "arrowdown" => "down",
                    "arrowleft" => "left",
                    "arrowright" => "right",
                    other => other,
                })
            }
        }
    }
    let key = key.ok_or_else(|| format!("{keys:?} has no key besides its modifiers"))?;
    Ok(Combo {
        key: key.to_owned(),
        modifiers,
    })
}

pub fn add(owner: &str, keys: &str, prevent: bool) -> Result<u32, String> {
    let combo = parse(keys)?;
    let mut bindings = lock(&BINDINGS);
    if bindings.len() >= MOST {
        return Err(format!("{MOST} keybinds are already registered"));
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    bindings.push(Binding {
        id,
        owner: owner.to_owned(),
        combo,
        prevent,
    });
    Ok(id)
}

pub fn remove(owner: &str, id: u32) {
    lock(&BINDINGS).retain(|binding| binding.id != id || binding.owner != owner);
}

pub fn release(owner: &str) {
    lock(&BINDINGS).retain(|binding| binding.owner != owner);
}

pub fn modifiers() -> Modifiers {
    Modifiers::from_bits(HELD.load(Ordering::Relaxed))
}

pub fn modifiers_changed(modifiers: Modifiers) {
    HELD.store(modifiers.bits(), Ordering::Relaxed);
}

// A key went down or up in a focused Phoenix window. True when a binding takes it from Phoenix.
pub fn key(kind: Kind, key: &str, modifiers: Modifiers) -> bool {
    modifiers_changed(modifiers);
    let key = key.to_lowercase();
    let event = |extra: serde_json::Value| {
        let mut event = json!({
            "key": key,
            "ctrl": modifiers.ctrl,
            "alt": modifiers.alt,
            "shift": modifiers.shift,
            "meta": modifiers.meta,
        });
        if let (Some(event), Some(extra)) = (event.as_object_mut(), extra.as_object()) {
            event.extend(extra.clone());
        }
        event.to_string()
    };
    let repeat = match kind {
        Kind::Down { repeat } => repeat,
        Kind::Up => {
            gateway::emit(KEY_EVENT, &event(json!({ "type": "up" })));
            return false;
        }
    };
    gateway::emit(KEY_EVENT, &event(json!({ "type": "down", "repeat": repeat })));
    let pressed: Vec<(u32, bool)> = lock(&BINDINGS)
        .iter()
        .filter(|binding| binding.combo.key == key && binding.combo.modifiers == modifiers)
        .map(|binding| (binding.id, binding.prevent))
        .collect();
    if !repeat {
        for &(id, _) in &pressed {
            gateway::emit(PRESS_EVENT, &event(json!({ "id": id })));
        }
    }
    pressed.iter().any(|&(_, prevent)| prevent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(key: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Result<Combo, String> {
        Ok(Combo {
            key: key.to_owned(),
            modifiers: Modifiers { ctrl, alt, shift, meta },
        })
    }

    #[test]
    fn keys_parse_into_gpui_names_with_their_modifiers() {
        assert_eq!(parse("ctrl+shift+k"), combo("k", true, false, true, false));
        assert_eq!(
            parse(" Control + Alt + Esc "),
            combo("escape", true, true, false, false)
        );
        assert_eq!(parse("cmd+arrowUp"), combo("up", false, false, false, true));
        assert_eq!(parse("ctrl++"), combo("+", true, false, false, false));
        assert_eq!(parse("F9"), combo("f9", false, false, false, false));
    }

    #[test]
    fn keys_without_exactly_one_key_are_refused() {
        for keys in ["", "ctrl", "ctrl+shift", "k+j", "ctrl++k", "ctrl+page down"] {
            assert!(parse(keys).is_err(), "{keys:?}");
        }
    }

    #[test]
    fn a_binding_takes_its_key_only_with_the_same_modifiers_and_only_its_owner_removes_it() {
        let id = add("TestKeybindOwner", "ctrl+alt+shift+meta+f13", true).unwrap();
        let all = Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            meta: true,
        };
        assert!(key(Kind::Down { repeat: false }, "F13", all));
        assert!(key(Kind::Down { repeat: true }, "f13", all));
        assert!(!key(Kind::Up, "f13", all));
        assert!(!key(
            Kind::Down { repeat: false },
            "f13",
            Modifiers { meta: false, ..all }
        ));
        assert_eq!(modifiers(), Modifiers { meta: false, ..all });
        remove("TestKeybindOther", id);
        assert!(key(Kind::Down { repeat: false }, "f13", all));
        release("TestKeybindOwner");
        assert!(!key(Kind::Down { repeat: false }, "f13", all));
    }
}
