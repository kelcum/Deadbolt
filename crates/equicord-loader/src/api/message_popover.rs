#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde_json::json;

use crate::api::chat_bar::icon_path;
use crate::api::gateway;
use crate::utils::sync::lock;

pub const CLICK_EVENT: &str = "equicord:messagePopover";
pub const SLOTS: u8 = 16;
const LABEL_LIMIT: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub id: u32,
    pub slot: u8,
    pub icon: String,
    pub label: &'static str,
    owner: String,
}

static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

pub fn add(owner: &str, icon: &str, label: &str) -> Result<u32, String> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > LABEL_LIMIT || label.chars().any(char::is_control) {
        return Err(format!(
            "a message popover label needs 1 to {LABEL_LIMIT} characters and no control characters"
        ));
    }
    let icon = icon_path(icon).ok_or_else(|| format!("{icon:?} is not an icon name like \"Bell\""))?;
    let mut buttons = lock(&BUTTONS);
    let slot = (0..SLOTS)
        .find(|slot| buttons.iter().all(|button| button.slot != *slot))
        .ok_or_else(|| format!("the message popover already has {SLOTS} plugin buttons"))?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    buttons.push(Button {
        id,
        slot,
        icon,
        label: crate::components::gpui::intern(label.to_owned()),
        owner: owner.to_owned(),
    });
    Ok(id)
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

pub fn clicked(slot: u8, message: u64) {
    let Some(id) = lock(&BUTTONS)
        .iter()
        .find(|button| button.slot == slot)
        .map(|button| button.id)
    else {
        return;
    };
    gateway::emit(
        CLICK_EVENT,
        &json!({ "id": id, "messageId": message.to_string() }).to_string(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_take_free_slots_and_are_removed_only_by_their_owner() {
        let first = add("TestPopoverOwner", "Star", " Quote ").unwrap();
        let second = add("TestPopoverOwner", "icons/Copy.svg", "Copy").unwrap();
        let find = |id| buttons().into_iter().find(|button| button.id == id);
        let (one, two) = (find(first).unwrap(), find(second).unwrap());
        assert_eq!((one.icon.as_str(), one.label), ("icons/Star.svg", "Quote"));
        assert_ne!(one.slot, two.slot);
        remove("TestPopoverOther", first);
        assert!(find(first).is_some());
        remove("TestPopoverOwner", first);
        assert!(find(first).is_none());
        let third = add("TestPopoverOwner", "Star", "Again").unwrap();
        assert!(buttons().iter().filter(|button| button.slot == one.slot).count() <= 1);
        release("TestPopoverOwner");
        assert!(find(second).is_none() && find(third).is_none());
        assert!(add("TestPopoverOwner", "Star", "").is_err());
    }
}
