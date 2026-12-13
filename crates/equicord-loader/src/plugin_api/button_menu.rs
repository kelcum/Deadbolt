use core::ffi::c_void;

use serde_json::{Value, json};

use crate::components::gpui::{Div, Gpui, MenuMark, intern};
use crate::plugin_api::extensions::{self, ExtensionEntry};

const WIDTH: f32 = 220.0;
const GAP: f32 = 8.0;

#[derive(Clone, Copy)]
pub enum Placement {
    Above(f32),
    Below(f32),
    Right(f32),
}

pub fn attach(g: &Gpui, cell: Div, entry: &ExtensionEntry, placement: Placement) -> Div {
    let Some(items) = entry.meta["menu"].as_array().filter(|items| !items.is_empty()) else {
        return cell;
    };
    g.begin_menu_navigation();
    let mut panel = g.menu_panel(WIDTH);
    for item in items {
        let Some(item_id) = item["id"].as_str() else {
            continue;
        };
        let label = intern(item["label"].as_str().unwrap_or(item_id).to_owned());
        let mark = item["checked"].as_bool().map_or(MenuMark::None, MenuMark::Checkbox);
        let row = if item["disabled"].as_bool() == Some(true) {
            g.disabled_menu_row(label, mark)
        } else {
            let arg = intern(format!(
                "{}\x1f{}\x1f{}\x1f{}\x1f{item_id}",
                entry.slot, entry.target, entry.owner, entry.id
            ));
            g.menu_row(arg, label, mark, false, on_item)
        };
        panel = g.child(panel, row);
    }
    let layer = g.style(panel, |style| {
        style.put(style.layout.position, 1u8);
        match placement {
            Placement::Above(height) => {
                style.px::<1>(style.layout.inset + 16, height + GAP);
                style.px::<1>(style.layout.inset + 24, 0.0);
            }
            Placement::Below(height) => {
                style.px::<1>(style.layout.inset, height + GAP);
                style.px::<1>(style.layout.inset + 8, 0.0);
            }
            Placement::Right(width) => {
                style.px::<1>(style.layout.inset, 0.0);
                style.px::<1>(style.layout.inset + 24, width + GAP);
            }
        }
    });
    g.deferred_overlay(cell, layer, Some(dismiss))
}

fn on_item(arg: &'static str) {
    let mut parts = arg.splitn(5, '\x1f');
    let (Some(slot), Some(target), Some(owner), Some(id), Some(item_id)) =
        (parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return;
    };
    let Some(entry) = extensions::all_entries()
        .into_iter()
        .find(|entry| entry.slot == slot && entry.target == target && entry.owner == owner && entry.id == id)
    else {
        return;
    };
    let Some(mut items) = entry.meta["menu"].as_array().cloned() else {
        return;
    };
    let Some(item) = items.iter_mut().find(|item| item["id"] == item_id) else {
        return;
    };
    let open = match item["checked"].as_bool() {
        Some(checked) => {
            item["checked"] = json!(!checked);
            true
        }
        None => item["dontCloseOnAction"].as_bool() == Some(true),
    };
    let menu = if open { Value::Array(items) } else { Value::Null };
    extensions::update(owner, slot, target, id, json!({ "menu": menu }));
    crate::bridge::dispatch_event(
        "equicord:extension-menu",
        json!({ "slot": slot, "target": target, "owner": owner, "id": id, "item": item_id, "open": open }),
    );
}

fn dismiss(app: *mut c_void) {
    for entry in extensions::all_entries() {
        if entry.meta["menu"].is_array() {
            extensions::update(
                &entry.owner,
                &entry.slot,
                &entry.target,
                &entry.id,
                json!({ "menu": null }),
            );
        }
    }
    Gpui::notify_current_view(app);
}
