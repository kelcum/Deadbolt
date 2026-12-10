#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde_json::json;

use crate::api::gateway;
use crate::utils::sync::lock;

pub const CLICK_EVENT: &str = "equicord:chatBar";
const TOOLTIP_LIMIT: usize = 100;
const MOST: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub id: u32,
    // Doubles as the GPUI element id.
    pub key: &'static str,
    pub icon: String,
    pub tooltip: &'static str,
    pub active: bool,
    owner: String,
}

static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

// Phoenix's icon names, "Bell" or "icons/Bell.svg".
pub fn icon_path(icon: &str) -> Option<String> {
    let name = icon
        .strip_prefix("icons/")
        .and_then(|name| name.strip_suffix(".svg"))
        .unwrap_or(icon);
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())).then(|| format!("icons/{name}.svg"))
}

pub fn add(owner: &str, icon: &str, tooltip: &str) -> Result<u32, String> {
    let tooltip = tooltip.trim();
    if tooltip.is_empty() || tooltip.chars().count() > TOOLTIP_LIMIT || tooltip.chars().any(char::is_control) {
        return Err(format!(
            "a chat bar tooltip needs 1 to {TOOLTIP_LIMIT} characters and no control characters"
        ));
    }
    let icon = icon_path(icon).ok_or_else(|| format!("{icon:?} is not an icon name like \"Bell\""))?;
    let mut buttons = lock(&BUTTONS);
    if buttons.len() >= MOST {
        return Err(format!("the chat bar already has {MOST} plugin buttons"));
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    buttons.push(Button {
        id,
        key: crate::components::gpui::intern(format!("equicord-chat-bar-{id}")),
        icon,
        tooltip: crate::components::gpui::intern(tooltip.to_owned()),
        active: false,
        owner: owner.to_owned(),
    });
    Ok(id)
}

pub fn set_active(owner: &str, id: u32, active: bool) {
    if let Some(button) = lock(&BUTTONS)
        .iter_mut()
        .find(|button| button.id == id && button.owner == owner)
    {
        button.active = active;
    }
}

pub fn remove(owner: &str, id: u32) {
    lock(&BUTTONS).retain(|button| button.id != id || button.owner != owner);
}

pub fn release(owner: &str) {
    lock(&BUTTONS).retain(|button| button.owner != owner);
}

pub fn buttons() -> Vec<Button> {
    lock(&BUTTONS).clone()
}

pub fn clicked(key: &str) {
    let Some(id) = lock(&BUTTONS)
        .iter()
        .find(|button| button.key == key)
        .map(|button| button.id)
    else {
        return;
    };
    gateway::emit(CLICK_EVENT, &json!({ "id": id }).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_added_toggled_and_removed_only_by_their_owner() {
        let id = add("TestChatBarOwner", "Bell", " Silent ").unwrap();
        let find = || buttons().into_iter().find(|button| button.id == id);
        let button = find().unwrap();
        assert_eq!(
            (button.icon.as_str(), button.tooltip, button.active),
            ("icons/Bell.svg", "Silent", false)
        );
        set_active("TestChatBarOther", id, true);
        assert!(!find().unwrap().active);
        set_active("TestChatBarOwner", id, true);
        assert!(find().unwrap().active);
        remove("TestChatBarOther", id);
        assert!(find().is_some());
        release("TestChatBarOwner");
        assert!(find().is_none());
    }

    #[test]
    fn bad_icons_and_tooltips_are_refused() {
        assert_eq!(icon_path("icons/Bell.svg").as_deref(), Some("icons/Bell.svg"));
        for (icon, tooltip) in [
            ("Bell", ""),
            ("Bell", "a\nb"),
            ("../x", "Ok"),
            ("", "Ok"),
            ("Bell Ring", "Ok"),
        ] {
            assert!(
                add("TestChatBarRefused", icon, tooltip).is_err(),
                "{icon:?} {tooltip:?}"
            );
        }
    }
}
