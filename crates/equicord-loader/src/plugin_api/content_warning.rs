//! Cover matching message rows locally, including attachments and history, without changing their content.
use core::ffi::c_void;
use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::Value;

use crate::components::gpui::{Div, Gpui};
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};

static ENABLED: AtomicBool = AtomicBool::new(false);
static HOVERED: AtomicU64 = AtomicU64::new(0);
static RULES: RwLock<Option<Rules>> = RwLock::new(None);

struct Rules {
    words: Vec<String>,
    click: bool,
    revealed: BTreeMap<u64, u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Display {
    Original,
    Hovered(u64),
    Cover { key: u64, click: bool },
}

pub(crate) fn set(args: &Value) -> Result<Value, String> {
    let words = match &args[0] {
        Value::Null => Vec::new(),
        Value::Array(words) => words
            .iter()
            .filter_map(Value::as_str)
            .filter(|word| !word.trim().is_empty())
            .map(str::to_owned)
            .collect(),
        _ => return Err("Expected a list of trigger words or null".into()),
    };
    let active = !words.is_empty();
    *RULES.write().unwrap_or_else(|e| e.into_inner()) = active.then(|| Rules {
        words,
        click: args[1].as_bool().unwrap_or(false),
        revealed: BTreeMap::new(),
    });
    HOVERED.store(0, Ordering::Release);
    ENABLED.store(active, Ordering::Release);
    super::message_decorations::request_redraw();
    Ok(Value::Bool(true))
}

pub(crate) fn display(id: u64, content: impl FnOnce() -> Option<String>) -> Display {
    if id == 0 || !ENABLED.load(Ordering::Acquire) {
        return Display::Original;
    }
    let Some(text) = content() else {
        return Display::Original;
    };
    let guard = RULES.read().unwrap_or_else(|e| e.into_inner());
    let Some(rules) = guard.as_ref() else {
        return Display::Original;
    };
    if !rules.words.iter().any(|word| text.contains(word)) {
        return Display::Original;
    }
    // An edit to the message must not inherit the previous reveal.
    let key = fnv1a_64(FNV1A_64_OFFSET ^ id, text.as_bytes()).max(1);
    if rules.click && rules.revealed.get(&id) == Some(&key) {
        Display::Original
    } else if !rules.click && HOVERED.load(Ordering::Acquire) == key {
        Display::Hovered(key)
    } else {
        Display::Cover {
            key,
            click: rules.click,
        }
    }
}

fn reveal([id, key]: [u64; 2], app: *mut c_void) {
    if let Some(rules) = RULES.write().unwrap_or_else(|e| e.into_inner()).as_mut()
        && rules.click
    {
        if rules.revealed.len() >= 512 {
            rules.revealed.pop_first();
        }
        rules.revealed.insert(id, key);
    }
    Gpui::notify_current_view(app);
}

pub(super) fn hover(g: &Gpui, row: Div, key: u64) -> Div {
    g.attach_hover_id(row, key, &HOVERED, |_, _, app| Gpui::notify_current_view(app))
}

pub(super) fn cover(g: &Gpui, original: Div, id: u64, key: u64, click: bool) -> Div {
    let row = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.px::<4>(style.layout.padding, 10.0);
        style.put(style.layout.align_items, 4u8);
        style.background([0.63, 0.08, 0.22, 1.0]);
    });
    let row = g.child(row, original);
    let label = if click {
        "Content warning · Click to reveal"
    } else {
        "Content warning · Hover to reveal"
    };
    let row = g.child(row, g.text(label, 14.0, 500.0, [0.0, 0.0, 1.0, 1.0]));
    if click {
        g.attach_left_click_ids(row, [id, key], reveal)
    } else {
        hover(g, row, key)
    }
}

#[cfg(test)]
#[test]
fn hover_and_click_reveals_are_specific_to_the_message_and_text() {
    use crate::api::settings_model::tests::LOCK;
    use serde_json::json;

    let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let row = |id, text: &str| display(id, || Some(text.to_owned()));
    set(&json!([["", "a.b"], false])).unwrap();
    assert_eq!(row(1, "acb"), Display::Original);
    let Display::Cover { key, click: false } = row(1, "a.b") else {
        panic!("expected a hover warning");
    };
    HOVERED.store(key, Ordering::Release);
    assert_eq!(row(1, "a.b"), Display::Hovered(key));
    assert!(matches!(row(2, "a.b"), Display::Cover { .. }));
    HOVERED.store(0, Ordering::Release);
    assert!(matches!(row(1, "a.b"), Display::Cover { .. }));

    set(&json!([["a.b"], true])).unwrap();
    reveal([1, key], std::ptr::null_mut());
    assert_eq!(row(1, "a.b"), Display::Original);
    assert!(matches!(row(1, "a.b edited"), Display::Cover { click: true, .. }));
    assert!(matches!(row(2, "a.b"), Display::Cover { click: true, .. }));
    set(&json!([null, false])).unwrap();
    assert_eq!(
        display(1, || panic!("disabled warnings read content")),
        Display::Original
    );
}
