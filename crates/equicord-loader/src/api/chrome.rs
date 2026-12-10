#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde_json::json;

use crate::api::chat_bar::icon_path;
use crate::api::gateway;
use crate::components::gpui::intern;
use crate::utils::sync::lock;

pub const CLICK_EVENT: &str = "equicord:chrome";
const TEXT_LIMIT: usize = 100;
const MOST: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    Header,
    UserArea,
    ServersAbove,
    ServersBelow,
}

impl Bar {
    pub fn parse(name: &str) -> Option<Bar> {
        match name {
            "header" => Some(Bar::Header),
            "userArea" => Some(Bar::UserArea),
            "above" => Some(Bar::ServersAbove),
            "below" => Some(Bar::ServersBelow),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Bar::Header => "header bar",
            Bar::UserArea => "user area",
            Bar::ServersAbove | Bar::ServersBelow => "server list",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub id: u32,
    pub bar: Bar,
    // Doubles as the GPUI element id.
    pub key: &'static str,
    pub icon: Option<String>,
    pub text: Option<&'static str>,
    pub tooltip: &'static str,
    pub active: bool,
    owner: String,
}

static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

fn checked(text: &str, what: &str) -> Result<&'static str, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > TEXT_LIMIT || text.chars().any(char::is_control) {
        return Err(format!(
            "{what} needs 1 to {TEXT_LIMIT} characters and no control characters"
        ));
    }
    Ok(intern(text.to_owned()))
}

// Only server list items may show text instead of an icon.
pub fn add(owner: &str, bar: Bar, icon: Option<&str>, text: Option<&str>, tooltip: &str) -> Result<u32, String> {
    let tooltip = checked(tooltip, "a tooltip")?;
    let text = match (text, bar) {
        (None, _) => None,
        (Some(text), Bar::ServersAbove | Bar::ServersBelow) => Some(checked(text, "a server list text")?),
        (Some(_), _) => return Err(format!("a {} button shows an icon, not text", bar.name())),
    };
    let icon = match icon {
        Some(icon) => Some(icon_path(icon).ok_or_else(|| format!("{icon:?} is not an icon name like \"Bell\""))?),
        None if text.is_some() => None,
        None => return Err(format!("a {} button needs an icon", bar.name())),
    };
    let mut buttons = lock(&BUTTONS);
    if buttons.iter().filter(|button| button.bar == bar).count() >= MOST {
        return Err(format!("the {} already has {MOST} plugin items", bar.name()));
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    buttons.push(Button {
        id,
        bar,
        key: intern(format!("equicord-chrome-{id}")),
        icon,
        text,
        tooltip,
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

// The UI thread asks every frame, so a busy lock leaves the bar empty for one frame.
pub fn buttons(bar: Bar) -> Vec<Button> {
    BUTTONS.try_lock().map_or_else(
        |_| Vec::new(),
        |buttons| buttons.iter().filter(|button| button.bar == bar).cloned().collect(),
    )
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
    fn items_are_kept_per_bar_and_changed_only_by_their_owner() {
        let header = add("TestChromeOwner", Bar::Header, Some("Bell"), None, " Ping ").unwrap();
        let below = add("TestChromeOwner", Bar::ServersBelow, None, Some("12"), "Unread").unwrap();
        let find = |bar, id| buttons(bar).into_iter().find(|button| button.id == id);
        let button = find(Bar::Header, header).unwrap();
        assert_eq!(
            (button.icon.as_deref(), button.tooltip),
            (Some("icons/Bell.svg"), "Ping")
        );
        assert!(find(Bar::UserArea, header).is_none());
        assert_eq!(find(Bar::ServersBelow, below).unwrap().text, Some("12"));
        set_active("TestChromeOther", header, true);
        assert!(!find(Bar::Header, header).unwrap().active);
        set_active("TestChromeOwner", header, true);
        assert!(find(Bar::Header, header).unwrap().active);
        remove("TestChromeOther", below);
        assert!(find(Bar::ServersBelow, below).is_some());
        release("TestChromeOwner");
        assert!(find(Bar::Header, header).is_none() && find(Bar::ServersBelow, below).is_none());
    }

    #[test]
    fn text_is_only_for_the_server_list_and_everything_else_needs_an_icon() {
        for (bar, icon, text, tooltip) in [
            (Bar::Header, None, Some("1"), "Ok"),
            (Bar::UserArea, None, None, "Ok"),
            (Bar::ServersAbove, None, None, "Ok"),
            (Bar::Header, Some("Bell"), None, ""),
            (Bar::Header, Some("../x"), None, "Ok"),
            (Bar::ServersAbove, None, Some("a\nb"), "Ok"),
        ] {
            assert!(
                add("TestChromeRefused", bar, icon, text, tooltip).is_err(),
                "{bar:?} {icon:?} {text:?} {tooltip:?}"
            );
        }
        assert_eq!(Bar::parse("userArea"), Some(Bar::UserArea));
        assert_eq!(Bar::parse("side"), None);
    }
}
