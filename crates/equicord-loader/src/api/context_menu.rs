use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::api::gateway;
use crate::utils::sync::lock;

pub const CLICK_EVENT: &str = "equicord:contextMenu";
const LABEL_LIMIT: usize = 100;
const PER_MENU: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Message,
    User,
    Channel,
    Guild,
}

impl Menu {
    pub fn parse(name: &str) -> Option<Menu> {
        match name {
            "message" => Some(Menu::Message),
            "user" => Some(Menu::User),
            "channel" => Some(Menu::Channel),
            "guild" => Some(Menu::Guild),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u32,
    pub label: &'static str,
    pub danger: bool,
    owner: String,
    menu: Menu,
}

static ITEMS: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

// Labels stay alive as long as Phoenix keeps a menu row that borrows them.
fn intern(label: &str) -> &'static str {
    static LABELS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut labels = lock(&LABELS);
    if let Some(known) = labels.iter().find(|known| **known == label) {
        return known;
    }
    let label: &'static str = Box::leak(label.to_owned().into_boxed_str());
    labels.push(label);
    label
}

pub fn add(owner: &str, menu: Menu, label: &str, danger: bool) -> Result<u32, String> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > LABEL_LIMIT || label.chars().any(char::is_control) {
        return Err(format!(
            "a menu label needs 1 to {LABEL_LIMIT} characters and no control characters"
        ));
    }
    let mut items = lock(&ITEMS);
    if items.iter().filter(|item| item.menu == menu).count() >= PER_MENU {
        return Err(format!("the {menu:?} menu already has {PER_MENU} plugin items"));
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    items.push(Item {
        id,
        label: intern(label),
        danger,
        owner: owner.to_owned(),
        menu,
    });
    Ok(id)
}

pub fn remove(owner: &str, id: u32) {
    lock(&ITEMS).retain(|item| item.id != id || item.owner != owner);
}

pub fn release(owner: &str) {
    lock(&ITEMS).retain(|item| item.owner != owner);
}

pub fn items(menu: Menu) -> Vec<Item> {
    lock(&ITEMS).iter().filter(|item| item.menu == menu).cloned().collect()
}

pub fn clicked(id: u32, context: Value) {
    if !lock(&ITEMS).iter().any(|item| item.id == id) {
        return;
    }
    gateway::emit(CLICK_EVENT, &json!({ "id": id, "context": context }).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_are_listed_per_menu_and_removed_only_by_their_owner() {
        let first = add("TestMenuOwner", Menu::Channel, " Copy ", false).unwrap();
        let second = add("TestMenuOwner", Menu::Guild, "Leave", true).unwrap();
        assert_eq!(
            items(Menu::Channel)
                .iter()
                .filter(|item| item.owner == "TestMenuOwner")
                .map(|item| (item.id, item.label, item.danger))
                .collect::<Vec<_>>(),
            [(first, "Copy", false)]
        );
        remove("TestMenuOther", first);
        assert!(items(Menu::Channel).iter().any(|item| item.id == first));
        remove("TestMenuOwner", first);
        assert!(!items(Menu::Channel).iter().any(|item| item.id == first));
        release("TestMenuOwner");
        assert!(!items(Menu::Guild).iter().any(|item| item.id == second));
    }

    #[test]
    fn empty_long_and_control_labels_are_refused() {
        for label in ["", "  ", "a\nb", &"x".repeat(LABEL_LIMIT + 1)] {
            assert!(add("TestMenuLabels", Menu::User, label, false).is_err(), "{label:?}");
        }
    }
}
