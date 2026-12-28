//! Live native User Profile Sections (`equicord.ui.profileSections`) injection hook.
//!
//! Locates Phoenix's user profile popout body (`"profile_upsell.profile_popout"`) and the
//! about section (`"bot-profile-links-text"`), zero hex byte patterns. When visible
//! `profile_section` entries are registered in `crate::plugin_api::extensions`, appends a compact
//! native Equicord section card containing clickable entries that dispatch
//! `equicord:extension-click`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};

use crate::components::gpui::{self, Div, Gpui};
use crate::utils::flow::{self, Value};
use crate::utils::image::{Chosen, Image, Survivors, choose};
use crate::utils::ops::{Mem, Op, Reg};

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub(crate) mod leyline;
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub(crate) mod tabs;

static POPOUT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static MODAL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CARD_USER: AtomicUsize = AtomicUsize::new(0);
static MEMBER_SINCE_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
static MODAL_DATES: AtomicBool = AtomicBool::new(false);
static ROLES_TRAMP: AtomicUsize = AtomicUsize::new(0);
static SCOPE_USER: AtomicU64 = AtomicU64::new(0);
static SCOPE_APP: AtomicUsize = AtomicUsize::new(0);
static SCOPE_SIDE_BAR: AtomicBool = AtomicBool::new(false);
static CARD_MODE: AtomicUsize = AtomicUsize::new(0);
static MEMBER_SINCE_SHOWN: AtomicBool = AtomicBool::new(false);
static BEFORE_ROLES: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, target_arch = "x86_64"))]
static ROLE_SECTION: AtomicUsize = AtomicUsize::new(0);
static ACTIVITY_SHOWN: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, target_arch = "x86_64"))]
static BANNER_HEIGHT: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, target_arch = "x86_64"))]
static BANNER: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, target_arch = "x86_64"))]
static ACTIVITY_CARD: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, target_arch = "x86_64"))]
static PROFILE_PALETTE: AtomicBool = AtomicBool::new(false);

thread_local! {
    pub(crate) static COLLECTION_COLORS: std::cell::Cell<[Option<[f32; 4]>; 2]> = const { std::cell::Cell::new([None; 2]) };
}

const MAX_PROFILE_SECTIONS: usize = 8;
#[cfg(target_arch = "x86_64")]
const HOST_DIV_SIZE: usize = 0x88;
const BODY_ARGUMENTS: usize = 5;
const WINDOWS_ABOUT_ARGUMENTS: usize = 5;
const SYSV_ABOUT_ARGUMENTS: usize = 8;
const MAX_PROFILES: usize = 128;
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Section,
    Collection,
    Tab,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    owner: String,
    id: String,
    kind: Kind,
}

struct Factory {
    key: Key,
    priority: f64,
    modal: bool,
    label: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Card(bool),
    Modal,
    Tabs,
}

#[cfg_attr(
    not(all(target_arch = "x86_64", any(windows, target_os = "linux"))),
    allow(dead_code)
)]
struct Tab {
    key: Key,
    label: String,
    node: Json,
}

#[derive(Default)]
struct Resolved {
    sections: Vec<(String, String, Json, bool)>,
    tabs: Vec<Tab>,
    selected: Option<usize>,
}

#[derive(PartialEq)]
struct Rendered {
    label: Option<String>,
    node: Json,
}

struct Profile {
    has_activity: bool,
    request: u64,
    requested_at: Instant,
    pending: HashMap<Key, u64>,
    nodes: HashMap<Key, Rendered>,
    selected: Option<Key>,
}

struct Registry {
    factories: Vec<Factory>,
    profiles: HashMap<(u64, View), Profile>,
    next_request: u64,
}

impl Registry {
    fn invalidate(&mut self, matches: impl Fn(&Key) -> bool) {
        self.profiles.retain(|&(_, view), profile| {
            if view != View::Tabs {
                return false;
            }
            profile.nodes.retain(|key, _| !matches(key));
            profile.pending.retain(|key, _| !matches(key));
            if profile.selected.as_ref().is_some_and(&matches) {
                profile.selected = None;
            }
            profile.requested_at = Instant::now() - REFRESH_INTERVAL;
            !profile.nodes.is_empty() || !profile.pending.is_empty()
        });
    }
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| {
    Mutex::new(Registry {
        factories: Vec::new(),
        profiles: HashMap::new(),
        next_request: 1,
    })
});

pub fn register(owner: &str, id: &str, priority: f64, kind: Kind, modal: bool, label: &str) {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let factory = Factory {
        key: Key {
            owner: owner.to_owned(),
            id: id.to_owned(),
            kind,
        },
        priority,
        modal,
        label: label.to_owned(),
    };
    registry.invalidate(|key| key == &factory.key);
    if let Some(existing) = registry.factories.iter_mut().find(|entry| entry.key == factory.key) {
        *existing = factory;
    } else {
        registry.factories.push(factory);
    }
    drop(registry);
    gpui::redraw_workspace();
}

pub fn remove(owner: &str, id: &str, kind: Kind) -> bool {
    remove_where(|key| key.owner == owner && key.id == id && key.kind == kind)
}

pub fn clear_owner(owner: &str) {
    remove_where(|key| key.owner == owner);
}

fn remove_where(matches: impl Fn(&Key) -> bool) -> bool {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let before = registry.factories.len();
    registry.factories.retain(|factory| !matches(&factory.key));
    if registry.factories.len() == before {
        return false;
    }
    registry.invalidate(matches);
    drop(registry);
    gpui::redraw_workspace();
    true
}

pub fn kind(payload: &Json) -> Kind {
    if payload["isTab"] == true {
        Kind::Tab
    } else if payload["isCollection"] == true {
        Kind::Collection
    } else {
        Kind::Section
    }
}

fn render_request(payload: &Json) -> Option<(u64, u64, &str)> {
    Some((
        payload["userId"].as_str()?.parse().ok()?,
        payload["request"].as_str()?.parse().ok()?,
        payload["id"].as_str()?,
    ))
}

pub fn tab_selected(owner: &str, payload: &Json) -> bool {
    let Some((user, request, id)) = render_request(payload) else {
        return false;
    };
    let registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let Some(profile) = registry.profiles.get(&(user, View::Tabs)) else {
        return false;
    };
    profile
        .selected
        .as_ref()
        .is_some_and(|key| key.owner == owner && key.id == id && profile.pending.get(key) == Some(&request))
}

fn share_tab_scroll(node: &mut Json) {
    let Some(fields) = node.as_object_mut() else { return };
    if fields.get("type").and_then(Json::as_str) == Some("scroll") {
        fields.insert("type".into(), json!("stack"));
        fields.entry("gap").or_insert(json!(4));
        for key in ["id", "height", "maxHeight", "reservedHeight"] {
            fields.remove(key);
        }
    }
    if let Some(children) = fields.get_mut("children").and_then(Json::as_array_mut) {
        for child in children {
            share_tab_scroll(child);
        }
    }
}

pub fn accept(owner: &str, payload: &Json) -> bool {
    let Some((user, request, id)) = render_request(payload) else {
        return false;
    };
    let side_bar = payload["isSideBar"].as_bool() == Some(true);
    let modal = payload["isModal"].as_bool() == Some(true);
    let key = Key {
        owner: owner.to_owned(),
        id: id.to_owned(),
        kind: kind(payload),
    };
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let view = if !modal {
        View::Card(side_bar)
    } else if key.kind == Kind::Tab {
        View::Tabs
    } else {
        View::Modal
    };
    let Some(profile) = registry.profiles.get_mut(&(user, view)) else {
        return false;
    };
    if profile.pending.get(&key) != Some(&request) {
        return false;
    }
    profile.pending.remove(&key);
    let node = &payload["node"];
    let changed = if node.is_object() {
        let mut rendered = Rendered {
            label: payload["label"].as_str().map(str::to_owned),
            node: node.clone(),
        };
        if view == View::Tabs {
            share_tab_scroll(&mut rendered.node);
        }
        if profile.nodes.get(&key) == Some(&rendered) {
            return true;
        }
        profile.nodes.insert(key, rendered);
        true
    } else {
        if profile.selected.as_ref() == Some(&key) {
            profile.selected = None;
        }
        profile.nodes.remove(&key).is_some()
    };
    drop(registry);
    if changed {
        gpui::redraw_workspace();
    }
    true
}

fn resolve(user: u64, view: View) -> Resolved {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    if registry.factories.is_empty() || !crate::plugin_api::extensions::is_snowflake(user) {
        return Resolved::default();
    }
    let key = (user, view);
    let profile = registry.profiles.get(&key);
    let mut factories: Vec<_> = registry
        .factories
        .iter()
        .filter(|factory| match view {
            View::Tabs => factory.key.kind == Kind::Tab,
            View::Modal => factory.modal && factory.key.kind != Kind::Tab,
            View::Card(_) => factory.key.kind != Kind::Tab,
        })
        .collect();
    factories.sort_by(|a, b| {
        (a.key.kind == Kind::Collection)
            .cmp(&(b.key.kind == Kind::Collection))
            .then(b.priority.total_cmp(&a.priority))
    });
    let mut result = Resolved::default();
    if let Some(profile) = profile {
        for factory in &factories {
            let key = &factory.key;
            let Some(Rendered { label, node }) = profile.nodes.get(key) else {
                continue;
            };
            if key.kind == Kind::Tab {
                if profile.selected.as_ref() == Some(key) {
                    result.selected = Some(result.tabs.len());
                }
                result.tabs.push(Tab {
                    key: key.clone(),
                    label: label.as_ref().unwrap_or(&factory.label).clone(),
                    node: node.clone(),
                });
            } else {
                result.sections.push((
                    key.owner.clone(),
                    key.id.clone(),
                    node.clone(),
                    key.kind == Kind::Collection,
                ));
            }
        }
        if profile.requested_at.elapsed() < REFRESH_INTERVAL {
            return result;
        }
    }
    let factories: Vec<_> = factories
        .into_iter()
        .filter(|factory| profile.is_none_or(|profile| !profile.pending.contains_key(&factory.key)))
        .map(|factory| {
            (
                factory.key.clone(),
                profile.and_then(|p| p.selected.as_ref()) == Some(&factory.key),
            )
        })
        .collect();
    if factories.is_empty() {
        return result;
    }

    let needs_profile = profile.is_none();
    let request = registry.next_request;
    registry.next_request += 1;
    if needs_profile
        && registry.profiles.len() == MAX_PROFILES
        && let Some(oldest) = registry
            .profiles
            .iter()
            .min_by_key(|(_, profile)| profile.request)
            .map(|(&key, _)| key)
    {
        registry.profiles.remove(&oldest);
    }
    let now = Instant::now();
    let profile = registry.profiles.entry(key).or_insert_with(|| Profile {
        has_activity: false,
        request,
        requested_at: now,
        pending: HashMap::new(),
        nodes: HashMap::new(),
        selected: None,
    });
    profile.request = request;
    profile.requested_at = now;
    profile
        .pending
        .extend(factories.iter().map(|(key, _)| (key.clone(), request)));
    drop(registry);
    dispatch_render(user, view, request, factories);
    result
}

pub(crate) fn dispatch_tab_action(
    owner: &str,
    token: &str,
    action: &str,
    value: Option<&str>,
    pointer: Option<[f32; 2]>,
) {
    let Ok((user, id)) = serde_json::from_str::<(u64, String)>(token) else {
        return;
    };
    let mut payload = json!({
        "slot": "profile_tab", "owner": owner, "id": id, "action": action, "userId": user.to_string(),
    });
    if let Some(value) = value {
        payload["value"] = Json::String(value.to_owned());
    }
    if let Some([x, y]) = pointer {
        payload["pointer"] = json!({"clientX": x, "clientY": y});
    }
    refresh_tab(user, owner, &id, Some(payload));
}

pub(crate) fn refresh_tab(user: u64, owner: &str, id: &str, click: Option<Json>) {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let request = registry.next_request;
    let Some(profile) = registry.profiles.get_mut(&(user, View::Tabs)) else {
        return;
    };
    let Some(key) = profile
        .selected
        .as_ref()
        .filter(|key| key.owner == owner && key.id == id)
        .cloned()
    else {
        return;
    };
    profile.pending.insert(key.clone(), request);
    registry.next_request += 1;
    drop(registry);
    if let Some(payload) = click {
        crate::bridge::dispatch_event("equicord:extension-action", payload.clone());
        crate::bridge::dispatch_event("equicord:extension-click", payload);
    }
    dispatch_render(user, View::Tabs, request, vec![(key, true)]);
}

fn dispatch_render(user: u64, view: View, request: u64, factories: Vec<(Key, bool)>) {
    let factories: Vec<_> = factories
        .into_iter()
        .map(|(key, selected)| {
            (
                key.owner,
                key.id,
                key.kind == Kind::Collection,
                key.kind == Kind::Tab,
                selected,
            )
        })
        .collect();

    let event = json!({
        "userId": user.to_string(),
        "isSideBar": view == View::Card(true),
        "isModal": !matches!(view, View::Card(_)),
        "request": request.to_string(),
        "factories": factories,
    });
    if !crate::bridge::try_dispatch_event("equicord:render-profile-sections", event) {
        let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(profile) = registry.profiles.get_mut(&(user, view)) {
            profile.pending.retain(|_, pending| *pending != request);
        }
    }
}

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileBodies {
    pub popout_any: usize,
    pub about_div: Option<usize>,
    pub card_user: usize,
    pub card_mode: usize,
}

fn function_using(image: &Image, needle: &[u8]) -> Result<usize, String> {
    let found: Vec<usize> = functions_referencing(image, needle).into_iter().collect();
    let [function] = found[..] else {
        return Err(format!(
            "{} not unique ({} matches)",
            String::from_utf8_lossy(needle),
            found.len()
        ));
    };
    Ok(function)
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn hookable(image: &Image, bodies: &ProfileBodies) -> Result<(), String> {
    if image.arm64 {
        return Ok(());
    }
    use crate::utils::arguments::{Abi, abi};

    let about_arguments = if abi(image) == Ok(Abi::Win64) {
        WINDOWS_ABOUT_ARGUMENTS
    } else {
        SYSV_ABOUT_ARGUMENTS
    };
    let about = bodies.about_div.map(|about| (about, "about section", about_arguments));
    for (target, what, count) in [(bodies.popout_any, "popout body", BODY_ARGUMENTS)]
        .into_iter()
        .chain(about)
    {
        // A body that reads fewer arguments than its detour forwards ignores the rest.
        match crate::utils::arguments::forwards(image, target, count) {
            Ok(()) | Err(crate::utils::arguments::Refusal::Fewer { .. }) => {}
            Err(refusal) => return Err(refusal.describe(&format!("profile_sections: {what}"))),
        }
    }
    Ok(())
}

pub fn locate_profile_bodies(image: &Image) -> Result<ProfileBodies, String> {
    let popout_any = function_using(image, b"profile_upsell.profile_popout")?;
    let connections = functions_referencing(image, b"prof-connections-section");
    let tabs = functions_referencing(image, b"profile-tabs");
    let modal = functions_referencing(image, b"profile_upsell.profile_modal");
    // Newer builds inline the about section into the profile tabs body, which has no hookable about Div.
    let about_div = match choose(
        functions_referencing(image, b"profile-bio-emoji"),
        Survivors::One,
        |function| {
            if !connections.contains(&function) {
                return Err(format!("{function:#x} has no connections section"));
            }
            if tabs.contains(&function) {
                return Err(format!("{function:#x} also builds the profile tabs"));
            }
            if modal.contains(&function) {
                return Err(format!("{function:#x} is the whole profile modal"));
            }
            Ok(function)
        },
    ) {
        Chosen::One(function) => Some(function),
        Chosen::Refused { .. } | Chosen::NoCandidates => None,
        Chosen::Ambiguous(count) => return Err(format!("about section not unique ({count} matches)")),
    };
    let footer =
        function_using(image, b"prof-footer-view-full").or_else(|_| function_using(image, b"prof-view-full"))?;
    let (start, end) = image
        .function_bounds(footer)
        .ok_or_else(|| format!("no bounds for the card footer at {footer:#x}"))?;
    let mut loads = Vec::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        loads.push(match insn.op {
            Op::Load {
                dst,
                pair,
                mem: mem @ Mem { base: Some(base), .. },
                size: 8,
            } if dst.0 < Reg::SP.0 && !matches!(state.value(base), Value::Stack(_)) => {
                Some((base, mem.accessed(), dst, pair.is_some()))
            }
            _ => None,
        });
        ControlFlow::Continue(())
    });
    let mut offsets: Vec<usize> = loads
        .windows(3)
        .filter_map(|loads| match *loads {
            [Some((card, user, dst, false)), Some((tag, 0, _, true)), _] if tag == card && dst != card => Some(user),
            [
                Some((card, user, dst, false)),
                Some((tag, 0, _, false)),
                Some((id, 8, _, false)),
            ] if tag == card && id == card && dst != card => Some(user),
            _ => None,
        })
        .filter_map(|user| usize::try_from(user).ok().filter(|&user| user >= 0x100))
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    let [card_user] = offsets[..] else {
        return Err(format!("user id in the card not unique ({} matches)", offsets.len()));
    };
    let card_mode = flow::walk_with_output(image, popout_any, popout_any + 0x100, |insn, state| {
        let Op::Load {
            mem: mem @ Mem { base: Some(base), .. },
            size: 1,
            ..
        } = insn.op
        else {
            return ControlFlow::Continue(());
        };
        match state.value(base) {
            Value::Argument(0) => ControlFlow::Break(mem.accessed()),
            Value::Offset {
                from: flow::Holder::Argument(0),
                offset,
            } => ControlFlow::Break(offset + mem.accessed()),
            _ => ControlFlow::Continue(()),
        }
    })
    .and_then(|mode| usize::try_from(mode).ok())
    .filter(|&mode| mode > card_user)
    .ok_or_else(|| format!("no card mode read at the start of the popout body {popout_any:#x}"))?;
    Ok(ProfileBodies {
        popout_any,
        about_div,
        card_user,
        card_mode,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberSince {
    pub modal: usize,
    pub dates: usize,
    pub modal_app: bool,
}

pub fn find_member_since(image: &Image) -> Result<MemberSince, String> {
    locate_member_since(image, locate_profile_bodies(image)?.popout_any)
}

pub fn locate_member_since(image: &Image, card_body: usize) -> Result<MemberSince, String> {
    let modal = function_using(image, b"profile_upsell.profile_modal")?;
    let found: Vec<usize> = functions_referencing(image, b"member-since-discord-icon")
        .into_iter()
        .filter(|&dates| {
            let callers: BTreeSet<usize> = image
                .callers(dates)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .collect();
            callers.contains(&card_body) && callers.contains(&modal)
        })
        .collect();
    let [dates] = found[..] else {
        return Err(format!("member since dates not unique ({} matches)", found.len()));
    };
    let abi = crate::utils::arguments::abi(image).map_err(|refusal| refusal.describe("profile_sections"))?;
    let dates_arguments = match abi {
        crate::utils::arguments::Abi::Arm64 => 8,
        crate::utils::arguments::Abi::Win64 | crate::utils::arguments::Abi::SysV => 6,
    };
    for (target, what, count) in [(modal, "card modal", 8), (dates, "member since dates", dates_arguments)] {
        match crate::utils::arguments::forwards(image, target, count) {
            Ok(()) | Err(crate::utils::arguments::Refusal::Fewer { .. }) => {}
            Err(refusal) => return Err(refusal.describe(what)),
        }
    }
    let sites = image.callers(dates);
    let modal_app = !image.arm64
        && sites.len() == 2
        && image.function_bounds(modal).is_some_and(|(start, end)| {
            flow::walk(image, start, end, |insn, state| {
                if sites.contains(&insn.at) {
                    return ControlFlow::Break([3, 7].into_iter().any(|cx| {
                        state.argument(5)
                            == Value::Loaded {
                                from: flow::Holder::Argument(cx),
                                offset: 0,
                                size: 8,
                            }
                    }));
                }
                ControlFlow::Continue(())
            })
            .unwrap_or(false)
        });
    Ok(MemberSince {
        modal,
        dates,
        modal_app,
    })
}

fn on_profile_section_click(arg: &'static str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::plugin_api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

fn short_label(entry: &crate::plugin_api::extensions::ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["title"]
        .as_str()
        .or_else(|| entry.meta["label"].as_str())
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
        .unwrap_or(&entry.id)
        .trim();
    if raw.is_empty() {
        entry.id.clone()
    } else if raw.chars().count() > max_chars {
        let mut s: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        raw.to_owned()
    }
}

fn build_profile_sections_div(g: &Gpui, entries: &[crate::plugin_api::extensions::ExtensionEntry]) -> Option<Div> {
    if entries.is_empty() {
        return None;
    }
    let mut card = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<4>(style.layout.padding, 8.0);
        style.px::<4>(style.layout.corner_radii, 8.0);
        style.px::<2>(style.layout.gap, 6.0);
        style.border();
        style.background([0.65, 0.08, 0.16, 0.45]);
    });
    let heading = g.text("EQUICORD", 11.0, 700.0, [0.65, 0.12, 0.78, 1.0]);
    card = g.child(card, heading);

    // Lazily allocate `row` only when at least one button entry is rendered so we never
    // leak an unused host `Div` when all entries are custom `UiNode`s.
    let mut row: Option<Div> = None;
    for entry in entries.iter().take(MAX_PROFILE_SECTIONS) {
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let (owner, id) = (entry.owner.as_str(), entry.id.as_str());
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                g,
                "profile_section",
                owner,
                id,
                &entry.meta["node"],
            );
            card = g.child(card, rendered);
            continue;
        }
        let Ok(arg) = gpui::interned(&format!("profile_section\x1f{}\x1f{}", entry.owner, entry.id)) else {
            continue;
        };
        let mut r = row.take().unwrap_or_else(|| {
            g.style(g.flex(g.div()), |style| {
                style.width(1.0);
                style.put(style.layout.flex_wrap, 1u8);
                style.px::<2>(style.layout.gap, 6.0);
                style.put(style.layout.align_items, 4u8);
            })
        });
        let icon = g.valid_icon(&entry.meta);
        let has_label = entry.meta["title"]
            .as_str()
            .or_else(|| entry.meta["label"].as_str())
            .or_else(|| entry.meta["text"].as_str())
            .is_some_and(|s| !s.trim().is_empty());
        let icon_only =
            entry.meta["iconOnly"].as_bool().unwrap_or(!has_label) && entry.meta["showLabel"].as_bool() != Some(true);
        if let (Some(icon_path), true) = (icon, icon_only) {
            let tooltip = &short_label(entry, 32);
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            let btn = g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                28.0,
                18.0,
                6.0,
                color,
                hover,
                bg,
                on_profile_section_click,
            );
            r = g.child(r, btn);
        } else {
            let label = &short_label(entry, 24);
            let variant = Gpui::slot_button_variant(&entry.meta);
            r = g.button_for_icon(r, arg, label, variant, 0, icon, on_profile_section_click);
        }
        row = Some(r);
    }
    if let Some(r) = row {
        card = g.child(card, r);
    }
    Some(card)
}

fn entry_matches_profile_user(
    entry: &crate::plugin_api::extensions::ExtensionEntry,
    user_str: &str,
    guild_str: &str,
    ch_str: &str,
) -> bool {
    if entry.meta["hidden"].as_bool() == Some(true) || entry.meta["visible"].as_bool() == Some(false) {
        return false;
    }
    if let Some(aid) = entry.meta["authorId"].as_str().map(str::trim).filter(|s| !s.is_empty())
        && (user_str.is_empty() || aid != user_str)
    {
        return false;
    }
    crate::plugin_api::extensions::entry_matches_context(entry, "", ch_str, guild_str, user_str)
}

fn visible_profile_sections() -> Vec<crate::plugin_api::extensions::ExtensionEntry> {
    let all = crate::plugin_api::extensions::visible_for_slot("profile_section");
    if all.is_empty() {
        return all;
    }
    let ctx = crate::plugin_api::extensions::live_context();
    let user_str = if ctx.user_id != 0 {
        ctx.user_id.to_string()
    } else {
        String::new()
    };
    let guild_str = if ctx.guild_id != 0 {
        ctx.guild_id.to_string()
    } else {
        String::new()
    };
    let ch_str = if ctx.channel_id != 0 {
        ctx.channel_id.to_string()
    } else {
        String::new()
    };
    let mut seen = HashSet::new();
    all.into_iter()
        .filter(|e| e.meta["location"] != "roles" || ROLES_TRAMP.load(Ordering::Acquire) == 0)
        .filter(|e| entry_matches_profile_user(e, &user_str, &guild_str, &ch_str))
        .filter(|e| seen.insert((e.owner.clone(), e.id.clone())))
        .collect()
}

#[cfg(all(windows, target_arch = "x86_64"))]
static THEME_FIELDS: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
static PROFILE_LIGHT: AtomicUsize = AtomicUsize::new(2);

#[cfg(all(windows, target_arch = "x86_64"))]
fn theme_fields(image: &Image, body: usize) -> Option<(usize, usize)> {
    use crate::utils::{
        flow::Returns,
        ops::{Operand, Target},
    };
    let roles = function_using(image, b"pb-roles-last-{}-{}").ok()?;
    let mut common = None::<BTreeSet<_>>;
    for start in [roles, body] {
        let (_, end) = image.function_bounds(start)?;
        let mut candidates = BTreeSet::new();
        let mut functions = vec![(start, end, Returns::ThroughOutput, 1)];
        flow::walk_with_output::<()>(image, start, end, |insn, state| {
            if let Op::Call(Target::Direct(target)) = insn.op
                && state.argument(0) == Value::Argument(1)
                && let Some((_, end)) = image.function_bounds(target).filter(|&(from, _)| from == target)
            {
                functions.push((target, end, Returns::InRegister, 0));
            }
            ControlFlow::Continue(())
        });
        for (start, end, returns, props) in functions {
            let mut modes = HashMap::new();
            flow::walk_funclets::<()>(image, returns, (start, end), &[], |insn, state| {
                match insn.op {
                    Op::Compare {
                        lhs,
                        rhs: Operand::Imm(value @ (2 | 255)),
                    } => {
                        if let Value::Loaded {
                            from: flow::Holder::Argument(from),
                            offset,
                            size: 1,
                        } = state.operand(lhs)
                            && from == props
                        {
                            modes.entry(offset).or_insert_with(BTreeSet::new).insert(value);
                        }
                    }
                    Op::Call(Target::Direct(target)) => {
                        if let Value::Loaded {
                            from: flow::Holder::Argument(from),
                            offset,
                            size: 4,
                        } = state.argument(0)
                            && from == props
                            && modes.get(&(offset + 8)).is_some_and(|seen| seen.len() == 2)
                            && offset > 0
                        {
                            candidates.insert((target, offset as usize, offset as usize + 8));
                        }
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            });
        }
        if let Some(previous) = common.take() {
            candidates.retain(|field| previous.contains(field));
        }
        common = Some(candidates);
    }
    let fields = common?;
    let &(_, rgb, mode) = fields.first()?;
    (fields.len() == 1).then_some((rgb, mode))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn profile_contrast(mode: u8, rgb: u32) -> usize {
    match mode {
        0 => 1,
        1 => 0,
        2 => usize::from(299 * (rgb >> 16 & 255) + 587 * (rgb >> 8 & 255) + 114 * (rgb & 255) >= 127500),
        _ => 2,
    }
}

fn profile_is_light(profile: &Json) -> Option<bool> {
    ["guild_member_profile", "user_profile"]
        .into_iter()
        .find_map(|field| profile[field]["theme_colors"][0].as_u64())
        .map(|rgb| 299 * (rgb >> 16 & 255) + 587 * (rgb >> 8 & 255) + 114 * (rgb & 255) >= 127500)
}

fn light_profile(user: u64, guild: u64) -> bool {
    match PROFILE_LIGHT.load(Ordering::Relaxed) {
        0 => return false,
        1 => return true,
        _ => {}
    }
    type ProfileColors = HashMap<(u64, u64), (Instant, Option<bool>)>;
    static COLORS: LazyLock<Mutex<ProfileColors>> = LazyLock::new(Mutex::default);
    let mut colors = COLORS.lock().unwrap_or_else(|err| err.into_inner());
    let key = (user, guild);
    let cached = colors.get(&key).copied();
    if cached.is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(10)) {
        if colors.len() >= MAX_PROFILES {
            colors.clear();
        }
        colors.insert(key, (Instant::now(), cached.and_then(|(_, light)| light)));
        std::thread::spawn(move || {
            let id = user.to_string();
            let mut profile = crate::api::state::query(
                "profile",
                &id,
                &if guild == 0 { String::new() } else { guild.to_string() },
            );
            if guild != 0 && profile.is_null() {
                profile = crate::api::state::query("profile", &id, "");
            }
            let light = profile_is_light(&profile);
            let mut colors = COLORS.lock().unwrap_or_else(|err| err.into_inner());
            if let Some((_, old)) = colors.get_mut(&key)
                && *old != light
            {
                *old = light;
                drop(colors);
                gpui::redraw_workspace();
            }
        });
    }
    cached
        .and_then(|(_, light)| light)
        .unwrap_or_else(crate::api::styles::host_light_mode)
}

extern "C-unwind" fn append_role_control(mut list: usize, add_role: usize) -> usize {
    use crate::plugin_api::member_list_decorators::{Decoration, Icon, rows};
    // SAFETY: the checked two-argument append target is saved before redirecting this call.
    let append: extern "C-unwind" fn(usize, usize) -> usize =
        unsafe { core::mem::transmute(ROLES_TRAMP.load(Ordering::Acquire)) };
    let user = SCOPE_USER.load(Ordering::Relaxed);
    let Some(native) = crate::patches::better_activities::native() else {
        return append(list, add_role);
    };
    if list == 0 || !crate::plugin_api::extensions::is_snowflake(user) || !gpui::is_ready() {
        return append(list, add_role);
    }
    let ctx = crate::plugin_api::extensions::live_context();
    if ctx.guild_id == 0 {
        return append(list, add_role);
    }
    let guild = ctx.guild_id.to_string();
    let channel = ctx.channel_id.to_string();
    let user_id = user.to_string();
    for entry in crate::plugin_api::extensions::visible_for_slot("profile_section")
        .iter()
        .filter(|e| e.meta["location"] == "roles" && entry_matches_profile_user(e, &user_id, &guild, &channel))
        .take(MAX_PROFILE_SECTIONS)
    {
        let Some(icon) = Gpui.valid_icon(&entry.meta) else {
            continue;
        };
        let light = light_profile(user, ctx.guild_id);
        let payload = json!({
            "slot": "profile_section", "owner": entry.owner, "id": entry.id,
            "userId": user_id, "guildId": guild,
        });
        let button = Decoration {
            below_name: false,
            icon: Some(Icon::Native(icon.to_owned())),
            text: None,
            tooltip: Some(short_label(entry, 32)),
            color: [0.72, 0.08, if light { 0.18 } else { 0.9 }, 0.8],
            background: None,
            size: 14.0,
            click: Some(payload.to_string()),
        };
        // SAFETY: the role list owns each native element passed to its append function.
        unsafe {
            let item = rows::member_item(native, &button, native.scale());
            list = append(
                list,
                native.styled(item, |style| {
                    style.px::<4>(style.layout.padding, 4.0);
                    style.px::<4>(style.layout.corner_radii, 6.0);
                    style.border_with_color([0.0, 0.0, if light { 0.0 } else { 1.0 }, 0.13]);
                }),
            );
        }
    }
    append(list, add_role)
}

fn role_control_call(image: &Image, section: usize) -> Result<(usize, usize), String> {
    use crate::utils::image::Callees;
    let list = function_using(image, b"pb-roles-list")?;
    if !image.callees(section, Callees::DIRECT_AND_SLOT_CALLS).contains(&list) {
        return Err("profile does not build the role list".into());
    }
    let toggle = function_using(image, b"profile.roles-toggle")?;
    let calls = image.branches_of(list, Callees::DIRECT_AND_SLOT_CALLS);
    let [.., (_, build), (_, first), (site, last)] = calls[..] else {
        return Err("role list has no final controls".into());
    };
    if build != toggle || first != last {
        return Err("role list controls changed".into());
    }
    crate::utils::arguments::forwards(image, last, 2).map_err(|err| err.describe("role control"))?;
    Ok((site, last))
}

pub fn install_roles(image: &Image, section: usize) -> Result<(), String> {
    let (site, append) = role_control_call(image, section)?;
    crate::utils::hook::replace_direct_call(image, site, append, append_role_control as *const () as usize, || {
        ROLES_TRAMP.store(append, Ordering::Release);
        Ok(())
    })
}

#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
#[repr(u8)]
enum Placement {
    Card,
    Sections,
    Collections,
    BeforeContent,
    All,
    Activity,
    Modal,
}

#[cfg(any(test, all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
pub(crate) fn reset_tabs(user: u64) {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    registry.profiles.remove(&(user, View::Tabs));
}

#[cfg(any(test, all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
pub(crate) fn select_tab(user: u64, tab: Option<(&str, &str)>) {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let request = registry.next_request;
    let Some(profile) = registry.profiles.get_mut(&(user, View::Tabs)) else {
        return;
    };
    let key = tab.map(|(owner, id)| Key {
        owner: owner.to_owned(),
        id: id.to_owned(),
        kind: Kind::Tab,
    });
    if key.as_ref().is_some_and(|key| !profile.nodes.contains_key(key)) || profile.selected == key {
        return;
    }
    let mut changed = Vec::with_capacity(2);
    if let Some(previous) = profile.selected.take() {
        profile.pending.insert(previous.clone(), request);
        changed.push((previous, false));
    }
    if let Some(key) = key {
        profile.selected = Some(key.clone());
        profile.pending.insert(key.clone(), request);
        changed.push((key, true));
    }
    registry.next_request += 1;
    drop(registry);
    dispatch_render(user, View::Tabs, request, changed);
    gpui::redraw_workspace();
}

fn profile_sections_div(g: &Gpui, user_id: u64, side_bar: bool, placement: Placement) -> Option<Div> {
    let collections = matches!(placement, Placement::Collections | Placement::BeforeContent);
    let modal = placement == Placement::Modal;
    let mut card = if collections || modal {
        None
    } else {
        build_profile_sections_div(g, &visible_profile_sections())
    };
    if placement == Placement::Card {
        return card;
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    let native_activity = ACTIVITY_CARD.load(Ordering::Acquire) != 0;
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let native_activity = false;
    if !collections
        && !modal
        && !native_activity
        && let Some(activities) = crate::patches::better_activities::profile(g, user_id, side_bar, None, || {
            light_profile(user_id, crate::plugin_api::extensions::live_context().guild_id)
        })
    {
        card = Some(match card {
            Some(other) => g.child(activities, other),
            None => activities,
        });
    }
    let view = if modal { View::Modal } else { View::Card(side_bar) };
    let mut sections = std::panic::catch_unwind(|| resolve(user_id, view))
        .unwrap_or_default()
        .sections;
    #[cfg(all(windows, target_arch = "x86_64"))]
    if BANNER.load(Ordering::Acquire) != 0 {
        sections.retain(|(owner, _, _, collection)| owner != "Timezones" || *collection);
    }
    sections.retain(|(_, _, _, collection)| placement == Placement::All || *collection == collections);
    if sections.is_empty() {
        return card;
    }
    let mut column = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<2>(style.layout.gap, 8.0);
    });
    for (owner, id, node, collection) in &mut sections {
        let slot = if *collection {
            node["light"] = light_profile(user_id, crate::plugin_api::extensions::live_context().guild_id).into();
            "profile_collection"
        } else {
            "profile_section"
        };
        let rendered = crate::components::settings::tabs::plugins::render_extension_node(g, slot, owner, id, node);
        column = g.child(column, rendered);
    }
    if let Some(card) = card {
        column = g.child(column, card);
    }
    Some(column)
}

#[cfg(target_arch = "x86_64")]
extern "C" fn eq_profile_div_post(out: *mut u8, user_id: u64) {
    if crate::plugin_api::extensions::is_snowflake(user_id) {
        crate::plugin_api::extensions::record_profile_user(user_id);
    }
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    let g = Gpui;
    let Some(section) = build_profile_sections_div(&g, &visible_profile_sections()) else {
        return;
    };
    let mut orig_slot = core::mem::MaybeUninit::<Div>::zeroed();
    // SAFETY: `out` holds the initialized 0x88-byte host `Div` returned by Phoenix's profile
    // popout body. Copying exactly `HOST_DIV_SIZE` bytes avoids reading/writing past the sret slot.
    let orig = unsafe {
        core::ptr::copy_nonoverlapping(out, orig_slot.as_mut_ptr().cast::<u8>(), HOST_DIV_SIZE);
        orig_slot.assume_init()
    };
    let updated = core::mem::ManuallyDrop::new(g.child(orig, section));
    // SAFETY: writes exactly the 0x88-byte moved `Div` back into the caller's sret buffer.
    unsafe {
        core::ptr::copy_nonoverlapping((&*updated as *const Div).cast::<u8>(), out, HOST_DIV_SIZE);
    }
}

extern "C" fn eq_profile_popout_post(out: *mut [u64; 4], user_id: u64) {
    let side_bar = SCOPE_SIDE_BAR.load(Ordering::Relaxed);
    let activity = ACTIVITY_SHOWN.swap(false, Ordering::Relaxed);
    if !MEMBER_SINCE_SHOWN.swap(false, Ordering::Relaxed) {
        let placement = if activity || BEFORE_ROLES.load(Ordering::Relaxed) {
            Placement::Sections
        } else {
            Placement::All
        };
        eq_profile_any_post(out, user_id, side_bar, placement);
    }
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(profile) = registry.profiles.get_mut(&(user_id, View::Card(side_bar)))
        && profile.has_activity != activity
    {
        profile.has_activity = activity;
        drop(registry);
        gpui::redraw_workspace();
    }
}

extern "C" fn eq_member_since_post(out: *mut [u64; 4]) {
    let user_id = SCOPE_USER.load(Ordering::Relaxed);
    if user_id == 0 {
        return;
    }
    // SAFETY: the dates builder has returned its Option<AnyElement> in this slot.
    if out.is_null() || unsafe { (*out)[0] } == 0 {
        return;
    }
    MEMBER_SINCE_SHOWN.store(true, Ordering::Relaxed);
    let side_bar = SCOPE_SIDE_BAR.load(Ordering::Relaxed);
    let placement = if BEFORE_ROLES.load(Ordering::Relaxed)
        || ACTIVITY_SHOWN.load(Ordering::Relaxed)
        || had_activity(user_id, side_bar)
    {
        Placement::Sections
    } else {
        Placement::All
    };
    eq_profile_any_post(out, user_id, side_bar, placement);
}

fn had_activity(user: u64, side_bar: bool) -> bool {
    REGISTRY
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .profiles
        .get(&(user, View::Card(side_bar)))
        .is_some_and(|profile| profile.has_activity)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn role_section_calls(image: &Image, body: usize) -> Result<([usize; 2], usize), String> {
    let roles = function_using(image, b"pb-roles-last-{}-{}")?;
    let (_, end) = image.function_bounds(body).ok_or("profile body has no bounds")?;
    let sites: Vec<_> = image
        .calls_in(body, end)
        .into_iter()
        .filter_map(|(site, target)| (target == roles).then_some(site))
        .collect();
    let [first, second] = sites[..] else {
        return Err(format!("expected two profile role calls, found {}", sites.len()));
    };
    crate::utils::arguments::forwards(image, roles, 13).map_err(|err| err.describe("profile roles"))?;
    Ok(([first, second], roles))
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn role_section(
    out: *mut [u64; 4],
    card: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    h: usize,
    mode: u8,
    i: usize,
    j: usize,
    k: usize,
) -> *mut [u64; 4] {
    // SAFETY: Both profile calls return an optional AnyElement and forward the same 13 arguments.
    let original: extern "C-unwind" fn(
        *mut [u64; 4],
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        u8,
        usize,
        usize,
        usize,
    ) -> *mut [u64; 4] = unsafe { core::mem::transmute(ROLE_SECTION.load(Ordering::Acquire)) };
    let result = original(out, card, a, b, c, d, e, f, h, mode, i, j, k);
    let user = SCOPE_USER.load(Ordering::Relaxed);
    let side_bar = SCOPE_SIDE_BAR.load(Ordering::Relaxed);
    if user != 0
        && !ACTIVITY_SHOWN.load(Ordering::Relaxed)
        && !had_activity(user, side_bar)
        && !MEMBER_SINCE_SHOWN.load(Ordering::Relaxed)
        && !BEFORE_ROLES.load(Ordering::Relaxed)
        && eq_profile_any_post(out, user, side_bar, Placement::BeforeContent)
    {
        BEFORE_ROLES.store(true, Ordering::Relaxed);
    }
    result
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn banner_call(image: &Image, bodies: &ProfileBodies) -> Result<(usize, usize, usize), String> {
    let target = function_using(image, b"profile-banner-host")?;
    let [site] = image.call_refs(target)[..] else {
        return Err("profile banner call is not unique".into());
    };
    crate::utils::arguments::forwards(image, target, 5).map_err(|err| err.describe("profile banner"))?;
    let (_, end) = image.function_bounds(target).ok_or("profile banner has no bounds")?;
    let mut dimensions = BTreeSet::new();
    let mut card = false;
    let mut div = false;
    flow::walk_with_output::<()>(image, target, end, |insn, state| {
        match insn.op {
            Op::Load {
                dst,
                mem: mem @ Mem { base: Some(base), .. },
                size: 4,
                ..
            } if dst.0 >= 32 && state.value(base) == Value::Argument(1) && mem.accessed() > 0 => {
                dimensions.insert(mem.accessed() as usize);
            }
            Op::Load {
                mem: mem @ Mem { base: Some(base), .. },
                size: 8,
                ..
            } if state.value(base) == Value::Argument(0) && mem.accessed() as usize == bodies.card_user => card = true,
            Op::Call(crate::utils::ops::Target::Direct(callee)) if state.argument(0) == Value::Output => {
                div |= image
                    .function_bounds(callee)
                    .is_some_and(|(a, b)| gpui::surface_layers::returns_div(image, a, b));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    if !card || !div {
        return Err(format!("unrecognized profile banner (card {card}, div {div})"));
    }
    let mut heights = dimensions
        .iter()
        .filter(|&&offset| dimensions.contains(&(offset + size_of::<f32>())));
    let (Some(&height), None) = (heights.next(), heights.next()) else {
        return Err("profile banner height is not unique".into());
    };
    Ok((site, target, height))
}

#[cfg(all(windows, target_arch = "x86_64"))]
extern "C-unwind" fn banner(out: *mut u8, card: usize, a: usize, b: usize, cx: usize) -> *mut u8 {
    // SAFETY: The checked call target is saved before patching the call.
    let original: Body = unsafe { core::mem::transmute(BANNER.load(Ordering::Acquire)) };
    let result = original(out, card, a, b, cx);
    let user = card_user(card);
    if user == 0 || out.is_null() || !gpui::is_ready() {
        return result;
    }
    // SAFETY: The banner uses the same card and Context as the profile body.
    let (side_bar, app) = unsafe {
        (
            ((card + CARD_MODE.load(Ordering::Relaxed)) as *const u8).read() == 2,
            (cx as *const *mut core::ffi::c_void).read(),
        )
    };
    let label = REGISTRY
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .profiles
        .get(&(user, View::Card(side_bar)))
        .and_then(|profile| {
            profile.nodes.get(&Key {
                owner: "Timezones".to_owned(),
                id: "timezones-profile".to_owned(),
                kind: Kind::Section,
            })
        })
        .and_then(|Rendered { node, .. }| {
            Some((node["text"].as_str()?.to_owned(), node["tooltip"].as_str()?.to_owned()))
        });
    let Some((text, tooltip)) = label else {
        return result;
    };
    // SAFETY: The banner builder reads this float from its live profile props.
    let height = unsafe { ((a + BANNER_HEIGHT.load(Ordering::Relaxed)) as *const f32).read_unaligned() };
    if !(24.0..=1024.0).contains(&height) {
        return result;
    }
    gpui::render_with_app(app, || {
        let g = Gpui;
        let badge = g.style(g.div(), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset + 8, 8.0);
            style.px::<1>(style.layout.inset, height - 24.0);
            style.px::<1>(style.layout.size + 8, 20.0);
            style.px::<4>(style.layout.corner_radii, 4.0);
            style.px::<4>(style.layout.padding, 2.0);
            style.px::<1>(style.layout.padding + 8, 6.0);
            style.px::<1>(style.layout.padding + 24, 6.0);
            style.background([0., 0., 0., 0.5]);
        });
        let badge = g.child(badge, g.text(&text, 11., 500., [0., 0., 1., 1.]));
        let badge = g.child(badge, g.cover_button("timezones-profile", &tooltip, 2, |_| {}));
        let div = out.cast::<Div>();
        // SAFETY: The original initialized the verified Div return slot. Move it back with the badge attached.
        unsafe { div.write(g.child(div.read(), badge)) };
    });
    result
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn activity_call(image: &Image, body: usize) -> Result<(usize, usize, bool, usize), String> {
    let (_, end) = image.function_bounds(body).ok_or("profile body has no bounds")?;
    let cards = functions_referencing(image, b"activity-spotify-track");
    let calls: Vec<_> = image
        .calls_in(body, end)
        .into_iter()
        .filter(|(_, target)| cards.contains(target))
        .collect();
    let [(site, target)] = calls[..] else {
        return Err(format!("expected one profile activity call, found {}", calls.len()));
    };
    use crate::components::theme_engine::ManaTheme;
    let (props, arguments) = flow::walk_with_output(image, body, end, |insn, state| {
        if insn.at == site {
            let app = Value::Loaded {
                from: crate::utils::flow::Holder::Argument(3),
                offset: 0,
                size: 8,
            };
            let slots: Vec<usize> = [17, 18, 21].into_iter().filter(|&n| state.argument(n) == app).collect();
            let [slot] = slots[..] else {
                return ControlFlow::Break(None);
            };
            return ControlFlow::Break(Some((state.argument(5), slot + 1)));
        }
        ControlFlow::Continue(())
    })
    .flatten()
    .ok_or("profile activity has no unique app argument")?;
    crate::utils::arguments::forwards(image, target, arguments).map_err(|err| err.describe("profile activity"))?;
    let mut fields = BTreeSet::new();
    if let Some((_, end)) = image.function_bounds(target) {
        flow::walk_with_output::<()>(image, target, end, |insn, state| {
            if let Op::Load {
                mem: mem @ Mem { base: Some(base), .. },
                size: 8,
                ..
            } = insn.op
                && state.value(base) == Value::Argument(4)
            {
                fields.insert(mem.accessed() as usize);
            }
            if let Op::Call(crate::utils::ops::Target::Direct(getter)) = insn.op
                && let Value::Offset {
                    from: crate::utils::flow::Holder::Argument(4),
                    offset,
                } = state.argument(0)
            {
                flow::walk::<()>(image, getter, getter + 0x10, |insn, state| {
                    if let Op::Load { mem, size: 8, .. } = insn.op
                        && let Value::Loaded {
                            from: crate::utils::flow::Holder::Argument(0),
                            offset: field,
                            ..
                        } = state.load(mem, 0, 8)
                    {
                        fields.insert((offset + field) as usize);
                    }
                    ControlFlow::Continue(())
                });
            }
            ControlFlow::Continue(())
        });
    }
    let palette = props == Value::Argument(1)
        && fields.contains(&std::mem::offset_of!(ManaTheme, palette_tag))
        && fields.contains(&std::mem::offset_of!(ManaTheme, palette_ptr));
    Ok((site, target, palette, arguments))
}

#[cfg(all(windows, target_arch = "x86_64"))]
macro_rules! activity_card {
    ($name:ident, $($arg:ident: $ty:ty),+) => {
        extern "C-unwind" fn $name(out: *mut [u64; 4], $($arg: $ty),+) -> *mut [u64; 4] {
            // SAFETY: the app slot and the target's stack reads agree on this signature.
            let original: extern "C-unwind" fn(*mut [u64; 4], $($ty),+) -> *mut [u64; 4] =
                unsafe { core::mem::transmute(ACTIVITY_CARD.load(Ordering::Acquire)) };
            let result = original(out, $($arg),+);
            after_activity(out);
            result
        }
    };
}

#[cfg(all(windows, target_arch = "x86_64"))]
activity_card!(activity_card_18, a: usize, b: usize, c: u8, d: u8, e: usize, f: u8, h: usize,
    i: usize, j: usize, k: u8, l: usize, m: usize, n: usize, o: usize, p: usize, q: usize, app: usize);
#[cfg(all(windows, target_arch = "x86_64"))]
activity_card!(activity_card_19, a: usize, b: usize, c: u8, d: u8, e: usize, f: u8, h: usize,
    i: usize, j: usize, k: u8, l: usize, m: usize, n: usize, o: usize, p: usize, q: usize, r: usize, app: usize);
#[cfg(all(windows, target_arch = "x86_64"))]
activity_card!(activity_card_22, a: usize, b: usize, c: u8, d: u8, e: usize, f: u8, h: usize,
    i: usize, j: usize, k: u8, l: usize, m: usize, n: usize, o: usize, p: usize, q: usize, r: usize,
    s: usize, t: usize, u: usize, app: usize);

#[cfg(all(windows, target_arch = "x86_64"))]
fn after_activity(out: *mut [u64; 4]) {
    let user = SCOPE_USER.load(Ordering::Relaxed);
    if user != 0 && !ACTIVITY_SHOWN.swap(true, Ordering::Relaxed) {
        let side_bar = SCOPE_SIDE_BAR.load(Ordering::Relaxed);
        eq_profile_any_post(out, user, side_bar, Placement::Activity);
        if !BEFORE_ROLES.load(Ordering::Relaxed)
            && (!MEMBER_SINCE_SHOWN.load(Ordering::Relaxed) || had_activity(user, side_bar))
        {
            let presence = crate::api::state::query("presence", &user.to_string(), "");
            eq_profile_any_post(out, user, side_bar, collection_placement(&presence["activities"]));
        }
    }
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn collection_placement(activities: &Json) -> Placement {
    let mut cards = activities.as_array().into_iter().flatten().filter(|a| a["type"] != 4);
    if cards.next().is_some_and(|a| a["type"] != 2 && a["name"] != "Spotify")
        && cards.any(|a| a["type"] == 2 || a["name"] == "Spotify")
    {
        Placement::Collections
    } else {
        Placement::BeforeContent
    }
}

extern "C" fn eq_profile_any_post(out: *mut [u64; 4], user_id: u64, side_bar: bool, placement: Placement) -> bool {
    append_sections(out, user_id, side_bar, placement, SCOPE_APP.load(Ordering::Relaxed))
}

fn append_sections(out: *mut [u64; 4], user_id: u64, side_bar: bool, placement: Placement, app: usize) -> bool {
    if crate::plugin_api::extensions::is_snowflake(user_id) {
        crate::plugin_api::extensions::record_profile_user(user_id);
    }
    if out.is_null() || !gpui::is_ready() {
        return false;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` (or `Option<AnyElement>`) from modal body.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return false;
    }
    let g = Gpui;
    let app = app as *mut core::ffi::c_void;
    if placement == Placement::Activity {
        let Some(card) = gpui::render_with_app(app, || {
            crate::patches::better_activities::profile(&g, user_id, side_bar, Some(orig), || {
                light_profile(user_id, crate::plugin_api::extensions::live_context().guild_id)
            })
        }) else {
            return false;
        };
        g.into_any(card, out.cast());
        return true;
    }
    let Some(section) = gpui::render_with_app(app, || profile_sections_div(&g, user_id, side_bar, placement)) else {
        return false;
    };
    let outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<2>(style.layout.gap, 8.0);
    });
    let outer = if placement == Placement::BeforeContent {
        g.push_any(g.child(outer, section), orig)
    } else {
        g.child(g.push_any(outer, orig), section)
    };
    // SAFETY: `orig` was moved into `outer`; `into_any` writes the replacement `AnyElement` into `out`.
    g.into_any(outer, out.cast());
    true
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_profile_popout_entry();
    fn eq_profile_modal_entry();
    fn eq_member_since_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {eq_profile_popout_entry}",
    ".p2align 2",
    "{eq_profile_popout_entry}:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    mov x19, x8",
    "    mov x20, #0",
    crate::utils::arm64::page_access!("adrp x9, ", "strb wzr, [x9, ", "{side_bar}", "]"),
    "    cbz x0, 1f",
    "    cmp x0, #0x10000",
    "    b.lo 1f",
    crate::utils::arm64::page_access!("adrp x9, ", "ldr x9, [x9, ", "{card_user}", "]"),
    "    ldr x20, [x0, x9]",
    crate::utils::arm64::page_access!("adrp x9, ", "ldr x9, [x9, ", "{card_mode}", "]"),
    "    ldrb w10, [x0, x9]",
    "    cmp w10, #2",
    "    cset w10, eq",
    crate::utils::arm64::page_access!("adrp x9, ", "strb w10, [x9, ", "{side_bar}", "]"),
    "1:",
    "    ldr x10, [x3]",
    crate::utils::arm64::page_access!("adrp x9, ", "str x10, [x9, ", "{app}", "]"),
    crate::utils::arm64::page_access!("adrp x9, ", "strb wzr, [x9, ", "{shown}", "]"),
    crate::utils::arm64::page_access!("adrp x9, ", "str x20, [x9, ", "{scope}", "]"),
    crate::utils::arm64::load_trampoline!("{pop_tramp}"),
    "    blr x16",
    crate::utils::arm64::page_access!("adrp x9, ", "str xzr, [x9, ", "{scope}", "]"),
    "    mov x0, x19",
    "    mov x1, x20",
    "    bl {pop_post}",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    ".globl {eq_profile_modal_entry}",
    ".p2align 2",
    "{eq_profile_modal_entry}:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    mov x19, x8",
    "    mov x20, #0",
    "    cbz x0, 2f",
    "    cmp x0, #0x10000",
    "    b.lo 2f",
    crate::utils::arm64::page_access!("adrp x9, ", "ldr x9, [x9, ", "{card_user}", "]"),
    "    ldr x20, [x0, x9]",
    "2:",
    crate::utils::arm64::load_trampoline!("{mod_tramp}"),
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov w2, #0",
    "    mov w3, #0",
    "    bl {mod_post}",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    ".globl {eq_member_since_entry}",
    ".p2align 2",
    "{eq_member_since_entry}:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    str x19, [sp, #16]",
    "    mov x19, x8",
    crate::utils::arm64::load_trampoline!("{dates_tramp}"),
    "    blr x16",
    "    mov x0, x19",
    "    bl {dates_post}",
    "    ldr x19, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    pop_tramp = sym POPOUT_TRAMP,
    pop_post = sym eq_profile_popout_post,
    mod_tramp = sym MODAL_TRAMP,
    mod_post = sym eq_profile_any_post,
    dates_tramp = sym MEMBER_SINCE_TRAMP,
    dates_post = sym eq_member_since_post,
    card_user = sym CARD_USER,
    card_mode = sym CARD_MODE,
    side_bar = sym SCOPE_SIDE_BAR,
    scope = sym SCOPE_USER,
    app = sym SCOPE_APP,
    shown = sym MEMBER_SINCE_SHOWN,
    eq_profile_popout_entry = sym eq_profile_popout_entry,
    eq_profile_modal_entry = sym eq_profile_modal_entry,
    eq_member_since_entry = sym eq_member_since_entry,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image, member_since: Result<MemberSince, String>) -> String {
    use crate::utils::hook::Hook;
    let hooks = match locate_profile_bodies(image) {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: {err}"),
    };
    CARD_USER.store(hooks.card_user, Ordering::Relaxed);
    CARD_MODE.store(hooks.card_mode, Ordering::Relaxed);
    // SAFETY: both targets have zero stack arguments and standard `x8` sret return slots.
    let pop_hook = match unsafe {
        Hook::install(
            hooks.popout_any,
            eq_profile_popout_entry as *const () as usize,
            &POPOUT_TRAMP,
        )
    } {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: popout hook failed: {err}"),
    };
    let about = match hooks.about_div {
        Some(about_div) => {
            // SAFETY: like the popout, the about section has no stack arguments and an `x8` sret.
            match unsafe { Hook::install(about_div, eq_profile_modal_entry as *const () as usize, &MODAL_TRAMP) } {
                Ok(mod_hook) => std::mem::forget(mod_hook),
                Err(err) => return format!("profile_sections: modal hook failed: {err}"),
            }
            format!("{:#x}", about_div - image.base)
        }
        None => "none".to_owned(),
    };
    std::mem::forget(pop_hook);
    let member_since = match member_since {
        // SAFETY: the dates builder reads no stack argument, and its entry keeps x0 to x8.
        Ok(found) => match unsafe {
            Hook::install(
                found.dates,
                eq_member_since_entry as *const () as usize,
                &MEMBER_SINCE_TRAMP,
            )
        } {
            Ok(hook) => {
                std::mem::forget(hook);
                format!("member since at {:#x}", found.dates - image.base)
            }
            Err(err) => {
                MEMBER_SINCE_TRAMP.store(0, Ordering::Relaxed);
                format!("no member since: {err}")
            }
        },
        Err(err) => format!("no member since: {err}"),
    };
    format!(
        "profile_sections: hooked popout at {:#x}, about section at {about} and {member_since}, user at card {:#x}",
        hooks.popout_any - image.base,
        hooks.card_user
    )
}

#[cfg(target_arch = "x86_64")]
type Body = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize) -> *mut u8;

#[cfg(target_arch = "x86_64")]
fn card_user(card: usize) -> u64 {
    match CARD_USER.load(Ordering::Relaxed) {
        // SAFETY: `card` is the card Phoenix is rendering, and the offset was located in its footer.
        offset if offset != 0 && card >= 0x10000 => unsafe { ((card + offset) as *const u64).read_unaligned() },
        _ => 0,
    }
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn popout_detour(out: *mut u8, card: usize, a: usize, b: usize, cx: usize) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: Body = unsafe { core::mem::transmute(POPOUT_TRAMP.load(Ordering::Acquire)) };
    let user = card_user(card);
    // SAFETY: `card` is the card Phoenix is rendering, and the mode offset was located in this body.
    let side_bar = card >= 0x10000 && unsafe { ((card + CARD_MODE.load(Ordering::Relaxed)) as *const u8).read() } == 2;
    SCOPE_SIDE_BAR.store(side_bar, Ordering::Relaxed);
    #[cfg(windows)]
    if let Some(&(rgb, mode)) = THEME_FIELDS.get()
        && a >= 0x10000
    {
        // SAFETY: both builders read these fields from the same live profile props argument.
        let contrast = unsafe {
            let mode = ((a + mode) as *const u8).read();
            let rgb = if mode == 2 {
                ((a + rgb) as *const u32).read_unaligned()
            } else {
                0
            };
            profile_contrast(mode, rgb)
        };
        PROFILE_LIGHT.store(contrast, Ordering::Relaxed);
    }
    #[cfg(windows)]
    let previous_colors = {
        use crate::components::theme_engine::{ManaTheme, palette_token};
        let colors = if PROFILE_PALETTE.load(Ordering::Relaxed) && a >= 0x10000 {
            let theme = a as *const ManaTheme;
            // SAFETY: the activity builder reads both palette fields from these live profile props.
            unsafe {
                [
                    "user-profile-overlay-background",
                    "user-profile-overlay-background-hover",
                ]
                .map(|token| palette_token((*theme).palette_tag, (*theme).palette_ptr, token))
            }
        } else {
            [None; 2]
        };
        COLLECTION_COLORS.replace(colors)
    };
    MEMBER_SINCE_SHOWN.store(false, Ordering::Relaxed);
    BEFORE_ROLES.store(false, Ordering::Relaxed);
    ACTIVITY_SHOWN.store(false, Ordering::Relaxed);
    SCOPE_USER.store(user, Ordering::Relaxed);
    // SAFETY: `cx` is the card's `&mut Context`, which starts with its `&mut App`.
    SCOPE_APP.store(unsafe { (cx as *const usize).read() }, Ordering::Relaxed);
    let result = original(out, card, a, b, cx);
    SCOPE_USER.store(0, Ordering::Relaxed);
    eq_profile_popout_post(out.cast(), user);
    #[cfg(windows)]
    COLLECTION_COLORS.set(previous_colors);
    PROFILE_LIGHT.store(2, Ordering::Relaxed);
    result
}

#[cfg(target_arch = "x86_64")]
type Dates = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize) -> *mut u8;

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn member_since_detour(out: *mut u8, a: usize, b: usize, c: usize, d: usize, e: usize) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: Dates = unsafe { core::mem::transmute(MEMBER_SINCE_TRAMP.load(Ordering::Acquire)) };
    let result = original(out, a, b, c, d, e);
    #[cfg(any(windows, target_os = "linux"))]
    if SCOPE_USER.load(Ordering::Relaxed) == 0 && MODAL_DATES.load(Ordering::Acquire) && e >= 0x10000 {
        let user = super::nickname_icons::RENDERING_USER.get();
        if super::extensions::is_snowflake(user) {
            append_sections(out.cast(), user, false, Placement::Modal, e);
        }
        return result;
    }
    eq_member_since_post(out.cast());
    result
}

#[cfg(all(target_arch = "x86_64", windows))]
extern "C-unwind" fn about_detour(out: *mut u8, card: usize, a: usize, b: usize, cx: usize) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: Body = unsafe { core::mem::transmute(MODAL_TRAMP.load(Ordering::Acquire)) };
    let result = original(out, card, a, b, cx);
    eq_profile_div_post(out, card_user(card));
    result
}

#[cfg(all(target_arch = "x86_64", not(windows)))]
type About = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize, usize, usize) -> *mut u8;

#[cfg(all(target_arch = "x86_64", not(windows)))]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn about_detour(
    out: *mut u8,
    card: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: About = unsafe { core::mem::transmute(MODAL_TRAMP.load(Ordering::Acquire)) };
    let result = original(out, card, a, b, c, d, e, f);
    eq_profile_div_post(out, card_user(card));
    result
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image, member_since: Result<MemberSince, String>) -> String {
    use crate::utils::hook::Hook;
    let bodies = match locate_profile_bodies(image) {
        Ok(bodies) => bodies,
        Err(err) => return format!("profile_sections: {err}"),
    };
    if let Err(refusal) = hookable(image, &bodies) {
        return refusal;
    }
    CARD_USER.store(bodies.card_user, Ordering::Relaxed);
    CARD_MODE.store(bodies.card_mode, Ordering::Relaxed);
    #[cfg(windows)]
    if let Some(fields) = theme_fields(image, bodies.popout_any) {
        let _ = THEME_FIELDS.set(fields);
    }
    #[cfg(windows)]
    let activity = activity_call(image, bodies.popout_any);
    // SAFETY: every target starts a builder found by its strings, returns its element in the sret it takes
    // first, and its detour forwards every argument the check counted.
    let mut targets = vec![(bodies.popout_any, popout_detour as *const () as usize, &POPOUT_TRAMP)];
    targets.extend(
        bodies
            .about_div
            .map(|about_div| (about_div, about_detour as *const () as usize, &MODAL_TRAMP)),
    );
    if let Ok(found) = member_since {
        #[cfg(any(windows, target_os = "linux"))]
        MODAL_DATES.store(found.modal_app, Ordering::Release);
        targets.push((
            found.dates,
            member_since_detour as *const () as usize,
            &MEMBER_SINCE_TRAMP,
        ));
    }
    match unsafe { Hook::install_all(&targets) } {
        Ok(()) => {
            #[cfg(windows)]
            if let Err(err) = role_section_calls(image, bodies.popout_any).and_then(|(sites, target)| {
                for site in sites {
                    crate::utils::hook::replace_direct_call(
                        image,
                        site,
                        target,
                        role_section as *const () as usize,
                        || {
                            ROLE_SECTION.store(target, Ordering::Release);
                            Ok(())
                        },
                    )?;
                }
                Ok(())
            }) {
                crate::log(&format!("profile_sections: {err}"));
            }
            #[cfg(windows)]
            if let Err(err) = banner_call(image, &bodies).and_then(|(site, target, height)| {
                crate::utils::hook::replace_direct_call(image, site, target, banner as *const () as usize, || {
                    BANNER_HEIGHT.store(height, Ordering::Relaxed);
                    BANNER.store(target, Ordering::Release);
                    Ok(())
                })
            }) {
                crate::log(&format!("profile_sections: {err}"));
            }
            #[cfg(windows)]
            if let Err(err) = activity.and_then(|(site, target, palette, arguments)| {
                let detour = match arguments {
                    18 => activity_card_18 as *const (),
                    19 => activity_card_19 as *const (),
                    _ => activity_card_22 as *const (),
                };
                PROFILE_PALETTE.store(palette, Ordering::Relaxed);
                crate::utils::hook::replace_direct_call(image, site, target, detour as usize, || {
                    ACTIVITY_CARD.store(target, Ordering::Release);
                    Ok(())
                })
            }) {
                crate::log(&format!("profile_sections: {err}"));
            }
            format!(
                "profile_sections: hooked popout at {:#x}, about section at {} and {}, user at card {:#x}",
                bodies.popout_any - image.base,
                bodies
                    .about_div
                    .map_or("none".to_owned(), |about_div| format!("{:#x}", about_div - image.base)),
                member_since.map_or_else(
                    |err| format!("no member since: {err}"),
                    |found| format!("member since at {:#x}", found.dates - image.base)
                ),
                bodies.card_user
            )
        }
        Err((target, err)) => {
            MEMBER_SINCE_TRAMP.store(0, Ordering::Relaxed);
            format!("profile_sections: hook at {target:#x} failed: {err}")
        }
    }
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn test_age_sections(user: u64, side_bar: bool, age: Duration) {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    registry
        .profiles
        .get_mut(&(user, View::Card(side_bar)))
        .unwrap()
        .requested_at -= age;
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn test_sections(user: u64, side_bar: bool) -> Vec<(String, String, Json, bool)> {
    resolve(user, View::Card(side_bar)).sections
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn test_modal_sections(user: u64) -> Vec<(String, String, Json, bool)> {
    resolve(user, View::Modal).sections
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn test_age_tabs(user: u64) {
    REGISTRY
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .profiles
        .get_mut(&(user, View::Tabs))
        .unwrap()
        .requested_at -= REFRESH_INTERVAL;
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn test_tabs(user: u64) -> (Vec<(String, Json)>, Option<usize>) {
    let result = resolve(user, View::Tabs);
    (
        result.tabs.into_iter().map(|tab| (tab.label, tab.node)).collect(),
        result.selected,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Offset, Pins};

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn locates_the_profile_activity_and_banner_calls() {
        let Some((_mem, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let bodies = locate_profile_bodies(&image).unwrap();
        let (site, target, palette, arguments) = activity_call(&image, bodies.popout_any).unwrap();
        let mut pins = Pins::open(&image, "profile_activity");
        pins.address("site", site);
        pins.address("target", target);
        pins.pin("arguments", crate::utils::pins::Count(arguments));
        assert!(palette);
        banner_call(&image, &bodies).unwrap();
        role_section_calls(&image, bodies.popout_any).unwrap();
    }

    #[test]
    fn profile_contrast_prefers_the_server_theme() {
        let mut profile = json!({"user_profile": {"theme_colors": [0xbfbfbf, 0xaaaaaa]}});
        assert_eq!(profile_is_light(&profile), Some(true));
        profile["guild_member_profile"] = json!({"theme_colors": [0x252525, 0x303030]});
        assert_eq!(profile_is_light(&profile), Some(false));
        assert_eq!(profile_is_light(&Json::Null), None);
    }

    #[test]
    fn collections_precede_spotify_with_or_without_a_game() {
        let spotify = json!({"name": "Spotify", "type": 2});
        let game = json!({"name": "Gramophone", "type": 0});
        assert!(collection_placement(&json!([spotify])) == Placement::BeforeContent);
        assert!(collection_placement(&json!([{"type":4}, spotify, game])) == Placement::BeforeContent);
        assert!(collection_placement(&json!([game, spotify])) == Placement::Collections);
    }

    #[test]
    fn locates_the_control_after_the_role_toggle() {
        let Some((_mem, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let section = function_using(&image, b"pb-roles-last-{}-{}").unwrap();
        role_control_call(&image, section).unwrap();
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn profile_theme_uses_the_same_fields_for_roles_and_activities() {
        let Some((_mem, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let body = locate_profile_bodies(&image).unwrap().popout_any;
        assert!(theme_fields(&image, body).is_some());
    }

    #[test]
    fn profile_contrast_respects_explicit_and_automatic_modes() {
        assert_eq!(profile_contrast(0, 0), 1);
        assert_eq!(profile_contrast(1, 0xffffff), 0);
        assert_eq!(profile_contrast(2, 0xbfbfbf), 1);
        assert_eq!(profile_contrast(2, 0x111111), 0);
        assert_eq!(profile_contrast(255, 0), 2);
    }

    #[test]
    fn locates_profile_sections_hooks() {
        let Some((_mem, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let bodies = locate_profile_bodies(&image).expect("profile_sections hooks");
        let mut pins = Pins::open(&image, "profile_sections");
        pins.address("popout_any", bodies.popout_any);
        pins.pin("about_div", bodies.about_div.map(|at| Address(at - image.base)));
        pins.pin("card_user_offset", Offset(bodies.card_user));
        pins.pin("card_mode_offset", Offset(bodies.card_mode));
    }

    #[test]
    fn locates_the_x86_profile_bodies_and_the_card_user() {
        for (variable, about_arguments) in [("EQUICORD_TEST_PE", 5), ("EQUICORD_TEST_ELF", 8)] {
            let Some((_mem, image)) = load(variable) else {
                continue;
            };
            let bodies = locate_profile_bodies(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "profile_sections");
            pins.address("popout_any", bodies.popout_any);
            pins.pin("about_div", bodies.about_div.map(|at| Address(at - image.base)));
            pins.pin("card_user_offset", Offset(bodies.card_user));
            pins.pin("card_mode_offset", Offset(bodies.card_mode));
            assert_eq!(crate::utils::arguments::forwards(&image, bodies.popout_any, 5), Ok(()));
            let Some(about_div) = bodies.about_div else {
                continue;
            };
            let about = crate::utils::arguments::forwards(&image, about_div, about_arguments);
            assert!(
                matches!(about, Ok(()) | Err(crate::utils::arguments::Refusal::Fewer { .. })),
                "{variable}: {about:?}"
            );
        }
    }

    #[test]
    fn locates_the_member_since_dates_the_card_body_and_modal_share() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_mem, image)) = load(variable) else {
                continue;
            };
            let bodies = locate_profile_bodies(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let found = locate_member_since(&image, bodies.popout_any).ok();
            let mut pins = Pins::open(&image, "profile_sections_member_since");
            pins.pin("modal", found.map(|found| Address(found.modal - image.base)));
            pins.pin("dates", found.map(|found| Address(found.dates - image.base)));
            if let Some(found) = found
                && !image.arm64
            {
                assert!(found.modal_app, "{variable} missing modal app argument");
                let modal = crate::utils::arguments::forwards(&image, found.modal, 8);
                assert!(
                    matches!(modal, Ok(()) | Err(crate::utils::arguments::Refusal::Fewer { .. })),
                    "{variable}: {modal:?}"
                );
                if variable == "EQUICORD_TEST_PE" {
                    let start = found.modal;
                    // SAFETY: the test owns this copy of the image.
                    assert!(unsafe { image.write(start, &[0xe9, 0, 0, 0, 0x70]) });
                    assert!(locate_member_since(&image, bodies.popout_any).is_err());
                }
            }
        }
    }
}
