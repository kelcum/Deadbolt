#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::api::gateway;
use crate::utils::sync::lock;

pub const CLICK_EVENT: &str = "equicord:contextMenu";
pub const OPEN_EVENT: &str = "equicord:contextMenuOpen";
const LABEL_LIMIT: usize = 100;
const PER_MENU: usize = 32;
const DEPTH: usize = 3;
const NODES: usize = 64;
const KEPT: usize = 16;
// The builders run on every frame a menu is open, so a pause this long means it was opened again.
const REOPEN: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Message,
    User,
    Channel,
    Thread,
    GroupDm,
    Guild,
}

impl Menu {
    pub fn parse(name: &str) -> Option<Menu> {
        match name {
            "message" => Some(Menu::Message),
            "user" => Some(Menu::User),
            "channel" => Some(Menu::Channel),
            "thread" => Some(Menu::Thread),
            "gdm" => Some(Menu::GroupDm),
            "guild" => Some(Menu::Guild),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Menu::Message => "message",
            Menu::User => "user",
            Menu::Channel => "channel",
            Menu::Thread => "thread",
            Menu::GroupDm => "gdm",
            Menu::Guild => "guild",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Action,
    Checkbox,
    Radio,
    Separator,
}

impl Kind {
    fn parse(name: &str) -> Option<Kind> {
        match name {
            "action" => Some(Kind::Action),
            "checkbox" => Some(Kind::Checkbox),
            "radio" => Some(Kind::Radio),
            "separator" => Some(Kind::Separator),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u32,
    pub label: &'static str,
    pub kind: Kind,
    pub danger: bool,
    pub checked: bool,
    pub children: Vec<Item>,
    group: Option<String>,
    owner: String,
    menu: Menu,
}

struct Opening {
    serial: usize,
    menu: Menu,
    context: Value,
    seen: Instant,
    answers: Option<Vec<Item>>,
}

static ITEMS: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static PROVIDERS: Mutex<Vec<(String, Menu)>> = Mutex::new(Vec::new());
static OPENINGS: Mutex<VecDeque<Opening>> = Mutex::new(VecDeque::new());
static NEXT: AtomicU32 = AtomicU32::new(1);
static SERIAL: AtomicUsize = AtomicUsize::new(1);

// Labels stay alive as long as Phoenix keeps a menu row that borrows them.
fn intern(label: &str) -> &'static str {
    static LABELS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut labels = lock(&LABELS);
    let labels = labels.get_or_insert_default();
    if let Some(known) = labels.get(label) {
        return known;
    }
    let label: &'static str = Box::leak(label.to_owned().into_boxed_str());
    labels.insert(label);
    label
}

fn build(owner: &str, menu: Menu, spec: &Value, depth: usize, ids: &mut Vec<u32>) -> Result<Item, String> {
    if depth >= DEPTH {
        return Err(format!("menus nest at most {DEPTH} deep"));
    }
    if ids.len() >= NODES {
        return Err(format!("one menu entry has at most {NODES} rows"));
    }
    let kind = match spec.get("kind").and_then(Value::as_str) {
        Some(kind) => Kind::parse(kind).ok_or_else(|| format!("unknown menu row kind {kind}"))?,
        None => Kind::Action,
    };
    let label = spec.get("label").and_then(Value::as_str).unwrap_or_default().trim();
    if kind != Kind::Separator
        && (label.is_empty() || label.chars().count() > LABEL_LIMIT || label.chars().any(char::is_control))
    {
        return Err(format!(
            "a menu label needs 1 to {LABEL_LIMIT} characters and no control characters"
        ));
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    ids.push(id);
    let children = match spec.get("children").and_then(Value::as_array) {
        Some(children) if kind != Kind::Separator => children
            .iter()
            .map(|child| build(owner, menu, child, depth + 1, ids))
            .collect::<Result<_, _>>()?,
        _ => Vec::new(),
    };
    let flag = |name: &str| spec.get(name).and_then(Value::as_bool).unwrap_or(false);
    Ok(Item {
        id,
        label: intern(label),
        kind,
        danger: flag("danger"),
        checked: flag("checked"),
        children,
        group: spec.get("group").and_then(Value::as_str).map(str::to_owned),
        owner: owner.to_owned(),
        menu,
    })
}

// Adds a row and its children. The ids come back in the order the rows are listed, parents first.
pub fn add(owner: &str, menu: Menu, spec: &Value) -> Result<Vec<u32>, String> {
    let mut ids = Vec::new();
    let item = build(owner, menu, spec, 0, &mut ids)?;
    let mut items = lock(&ITEMS);
    if items.iter().filter(|item| item.menu == menu).count() >= PER_MENU {
        return Err(format!("the {} menu already has {PER_MENU} plugin items", menu.name()));
    }
    items.push(item);
    Ok(ids)
}

pub fn remove(owner: &str, id: u32) {
    lock(&ITEMS).retain(|item| item.id != id || item.owner != owner);
}

pub fn provide(owner: &str, menu: Menu, on: bool) {
    let mut providers = lock(&PROVIDERS);
    if on {
        providers.push((owner.to_owned(), menu));
    } else if let Some(at) = providers
        .iter()
        .position(|(who, provided)| who == owner && *provided == menu)
    {
        providers.remove(at);
    }
}

pub fn release(owner: &str) {
    lock(&ITEMS).retain(|item| item.owner != owner);
    lock(&PROVIDERS).retain(|(who, _)| who != owner);
    for opening in lock(&OPENINGS).iter_mut() {
        if let Some(answers) = &mut opening.answers {
            answers.retain(|item| item.owner != owner);
        }
    }
}

pub fn items(menu: Menu) -> Vec<Item> {
    lock(&ITEMS).iter().filter(|item| item.menu == menu).cloned().collect()
}

pub fn wanted(menu: Menu) -> bool {
    lock(&ITEMS).iter().any(|item| item.menu == menu) || lock(&PROVIDERS).iter().any(|(_, provided)| *provided == menu)
}

// One serial per opening of a menu. Plugins that decide per opening are asked once.
pub fn open(menu: Menu, context: Value) -> usize {
    let mut openings = lock(&OPENINGS);
    if let Some(last) = openings
        .back_mut()
        .filter(|last| last.menu == menu && last.context == context && last.seen.elapsed() < REOPEN)
    {
        last.seen = Instant::now();
        return last.serial;
    }
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let event = json!({ "menu": menu.name(), "serial": serial, "context": context }).to_string();
    openings.push_back(Opening {
        serial,
        menu,
        context,
        seen: Instant::now(),
        answers: None,
    });
    if openings.len() > KEPT {
        openings.pop_front();
    }
    drop(openings);
    if lock(&PROVIDERS).iter().any(|(_, provided)| *provided == menu) {
        gateway::emit(OPEN_EVENT, &event);
    }
    serial
}

pub fn context(serial: usize) -> Option<Value> {
    lock(&OPENINGS)
        .iter()
        .find(|opening| opening.serial == serial)
        .map(|opening| opening.context.clone())
}

// The plugin rows of one opening. While a plugin has not answered yet, the last answer for the same place stands in.
pub fn rows(menu: Menu, serial: usize) -> Vec<Item> {
    let mut rows = items(menu);
    let openings = lock(&OPENINGS);
    let Some(at) = openings.iter().position(|opening| opening.serial == serial) else {
        return rows;
    };
    let context = &openings[at].context;
    let answered = openings
        .range(..=at)
        .rev()
        .filter(|opening| opening.menu == menu && opening.context == *context)
        .find_map(|opening| opening.answers.as_ref());
    rows.extend(answered.into_iter().flatten().cloned());
    rows
}

pub fn answer(owner: &str, serial: usize, specs: &Value) -> Result<Vec<u32>, String> {
    let menu = lock(&OPENINGS)
        .iter()
        .find(|opening| opening.serial == serial)
        .map(|opening| opening.menu)
        .ok_or("that menu is gone")?;
    let mut ids = Vec::new();
    let items = specs
        .as_array()
        .ok_or("the rows must be a list")?
        .iter()
        .map(|spec| build(owner, menu, spec, 0, &mut ids))
        .collect::<Result<Vec<_>, _>>()?;
    if items.len() > PER_MENU {
        return Err(format!("one plugin adds at most {PER_MENU} rows to a menu"));
    }
    let mut openings = lock(&OPENINGS);
    let opening = openings
        .iter_mut()
        .find(|opening| opening.serial == serial)
        .ok_or("that menu is gone")?;
    let answers = opening.answers.get_or_insert_default();
    answers.retain(|item| item.owner != owner);
    answers.extend(items);
    Ok(ids)
}

fn find(items: &[Item], id: u32) -> Option<&Item> {
    items.iter().find_map(|item| {
        if item.id == id {
            Some(item)
        } else {
            find(&item.children, id)
        }
    })
}

fn uncheck(items: &mut [Item], owner: &str, group: &str) {
    for item in items {
        if item.kind == Kind::Radio && item.owner == owner && item.group.as_deref() == Some(group) {
            item.checked = false;
        }
        uncheck(&mut item.children, owner, group);
    }
}

fn check(items: &mut [Item], id: u32) {
    for item in items {
        if item.id == id {
            item.checked = match item.kind {
                Kind::Checkbox => !item.checked,
                Kind::Radio => true,
                Kind::Action | Kind::Separator => item.checked,
            };
        }
        check(&mut item.children, id);
    }
}

// Flips a checkbox, or checks a radio row and unchecks the rest of its group. None when the id is not in `items`.
fn toggle(items: &mut [Item], id: u32) -> Option<Option<bool>> {
    let (kind, owner, group) = find(items, id).map(|item| (item.kind, item.owner.clone(), item.group.clone()))?;
    if let (Kind::Radio, Some(group)) = (kind, &group) {
        uncheck(items, &owner, group);
    }
    check(items, id);
    let item = find(items, id)?;
    Some(matches!(item.kind, Kind::Checkbox | Kind::Radio).then_some(item.checked))
}

pub fn children(id: u32) -> Vec<Item> {
    if let Some(item) = find(&lock(&ITEMS), id) {
        return item.children.clone();
    }
    lock(&OPENINGS)
        .iter()
        .find_map(|opening| find(opening.answers.as_deref()?, id).map(|item| item.children.clone()))
        .unwrap_or_default()
}

pub fn clicked(id: u32, context: Value) {
    let mut checked = toggle(&mut lock(&ITEMS), id);
    if checked.is_none() {
        checked = lock(&OPENINGS)
            .iter_mut()
            .find_map(|opening| toggle(opening.answers.as_mut()?, id));
    }
    let Some(checked) = checked else {
        return;
    };
    gateway::emit(
        CLICK_EVENT,
        &json!({ "id": id, "context": context, "checked": checked }).to_string(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(label: &str) -> Value {
        json!({ "label": label })
    }

    #[test]
    fn items_are_listed_per_menu_and_removed_only_by_their_owner() {
        let first = add("TestMenuOwner", Menu::Channel, &row(" Copy ")).unwrap()[0];
        let second = add(
            "TestMenuOwner",
            Menu::Guild,
            &json!({ "label": "Leave", "danger": true }),
        )
        .unwrap()[0];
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
            assert!(add("TestMenuLabels", Menu::User, &row(label)).is_err(), "{label:?}");
        }
        assert!(add("TestMenuLabels", Menu::User, &json!({ "kind": "separator" })).is_ok());
        release("TestMenuLabels");
    }

    #[test]
    fn children_get_ids_after_their_parent_and_nest_three_deep_at_most() {
        let tree = json!({ "label": "Tools", "children": [{ "label": "One" }, { "label": "Two", "children": [{ "label": "Deep" }] }] });
        let ids = add("TestMenuTree", Menu::Message, &tree).unwrap();
        assert_eq!(ids.len(), 4);
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            children(ids[0]).iter().map(|item| item.label).collect::<Vec<_>>(),
            ["One", "Two"]
        );
        let deeper = json!({ "label": "A", "children": [{ "label": "B", "children": [{ "label": "C", "children": [{ "label": "D" }] }] }] });
        assert!(add("TestMenuTree", Menu::Message, &deeper).is_err());
        release("TestMenuTree");
    }

    #[test]
    fn a_checkbox_flips_and_a_radio_unchecks_the_rest_of_its_group() {
        let ids = add(
            "TestMenuChecks",
            Menu::User,
            &json!({ "label": "Size", "children": [
                { "label": "Small", "kind": "radio", "group": "size", "checked": true },
                { "label": "Large", "kind": "radio", "group": "size" },
                { "label": "Bold", "kind": "checkbox" },
            ] }),
        )
        .unwrap();
        let checked = || children(ids[0]).iter().map(|item| item.checked).collect::<Vec<_>>();
        assert_eq!(toggle(&mut lock(&ITEMS), ids[2]), Some(Some(true)));
        assert_eq!(checked(), [false, true, false]);
        assert_eq!(toggle(&mut lock(&ITEMS), ids[3]), Some(Some(true)));
        assert_eq!(toggle(&mut lock(&ITEMS), ids[3]), Some(Some(false)));
        assert_eq!(toggle(&mut lock(&ITEMS), ids[0]), Some(None));
        release("TestMenuChecks");
    }

    #[test]
    fn an_opening_keeps_its_serial_until_the_menu_pauses_and_answers_stand_in_for_the_next_one() {
        provide("TestMenuOpen", Menu::GroupDm, true);
        let context = json!({ "channelId": "1" });
        let first = open(Menu::GroupDm, context.clone());
        assert_eq!(open(Menu::GroupDm, context.clone()), first);
        answer("TestMenuOpen", first, &json!([{ "label": "Late" }])).unwrap();
        assert_eq!(rows(Menu::GroupDm, first).len(), 1);
        lock(&OPENINGS).back_mut().unwrap().seen -= REOPEN;
        let second = open(Menu::GroupDm, context.clone());
        assert_ne!(second, first);
        assert_eq!(rows(Menu::GroupDm, second)[0].label, "Late");
        assert!(answer("TestMenuOpen", usize::MAX, &json!([])).is_err());
        release("TestMenuOpen");
        assert!(rows(Menu::GroupDm, second).is_empty());
    }
}
