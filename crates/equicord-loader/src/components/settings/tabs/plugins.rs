#[cfg(windows)]
use std::collections::BTreeMap;
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde_json::Value;

use crate::api::settings_model::{self, Literal, Setting};
#[cfg(windows)]
use crate::api::{recognition, rest, users};
#[cfg(windows)]
use crate::components::artwork;
#[cfg(windows)]
use crate::components::gpui::{redraw_view, ViewRefusal};
use crate::components::gpui::{Choice, Div, Gpui};
use crate::patches::relaunch;
use crate::plugins::{self, Plugin};

const SURFACE: [f32; 4] = [0.65, 0.08, 0.52, 0.05];
const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.86, 1.0];
const ICON: [f32; 4] = [0.0, 0.0, 0.73, 1.0];

// GPUI AlignItems / JustifyContent discriminants.
const START: u8 = 0;
const FLEX_END: u8 = 3;
const CENTER: u8 = 4;
const SPACE_BETWEEN: u8 = 6;
const SPACE_EVENLY: u8 = 7;

// Mana button variants.
const PRIMARY: u8 = 0;
const SECONDARY: u8 = 1;
const DANGER: u8 = 2;

const SHOW_ALL: &str = "show-all";
const SHOW_ENABLED: &str = "show-enabled";
const SHOW_DISABLED: &str = "show-disabled";
const SHOW_USERPLUGINS: &str = "show-userplugins";

const STATUSES: [Choice; 4] = [
    Choice {
        label: "Show All",
        value: SHOW_ALL,
        icon: None,
    },
    Choice {
        label: "Show Enabled",
        value: SHOW_ENABLED,
        icon: None,
    },
    Choice {
        label: "Show Disabled",
        value: SHOW_DISABLED,
        icon: None,
    },
    Choice {
        label: "Show UserPlugins",
        value: SHOW_USERPLUGINS,
        icon: None,
    },
];

static RESTART: AtomicBool = AtomicBool::new(false);
static SEARCH: Mutex<String> = Mutex::new(String::new());
static STATUS: Mutex<&'static str> = Mutex::new(SHOW_ALL);
static TAGS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

// Native text borrows its string for as long as Phoenix keeps the element.
pub(super) fn intern(text: String) -> &'static str {
    static TEXTS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut texts = TEXTS.lock().unwrap_or_else(|err| err.into_inner());
    let texts = texts.get_or_insert_default();
    match texts.get(text.as_str()) {
        Some(text) => text,
        None => {
            let text: &'static str = Box::leak(text.into_boxed_str());
            texts.insert(text);
            text
        }
    }
}

// Users whose profile Discord refuses, so Phoenix's profile view would show only the ID.
static REFUSED: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

#[cfg(windows)]
enum Avatar {
    Loading,
    Ready(&'static str),
    Failed(std::time::Instant),
}

// How long a failed avatar waits before the next draw asks for it again.
#[cfg(windows)]
const RETRY: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(windows)]
fn wanted(avatar: Option<&Avatar>, now: std::time::Instant) -> bool {
    match avatar {
        None => true,
        Some(Avatar::Loading | Avatar::Ready(_)) => false,
        Some(Avatar::Failed(at)) => now.saturating_duration_since(*at) >= RETRY,
    }
}

// Discord's answer for a profile it will not show, as opposed to a lookup that failed.
#[cfg(windows)]
fn refuses(status: u16) -> bool {
    matches!(status, 403 | 404)
}

// The asset path once the avatar is downloaded. A call starts the download when none
// runs: the hash from Phoenix's user store, else GET /users/<id>/profile, then the CDN,
// or Discord's default avatar. The modal redraws once it lands.
#[cfg(windows)]
fn avatar(id: u64) -> Option<&'static str> {
    static AVATARS: Mutex<BTreeMap<u64, Avatar>> = Mutex::new(BTreeMap::new());
    fn settle(id: u64, avatar: Avatar) {
        AVATARS.lock().unwrap_or_else(|err| err.into_inner()).insert(id, avatar);
    }
    let mut avatars = AVATARS.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(Avatar::Ready(path)) = avatars.get(&id) {
        return Some(path);
    }
    if !wanted(avatars.get(&id), std::time::Instant::now()) {
        return None;
    }
    avatars.insert(id, Avatar::Loading);
    drop(avatars);
    fn download(id: u64, hash: Option<String>) {
        std::thread::spawn(move || {
            let url = match hash {
                Some(hash) => format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size=64"),
                None => format!("https://cdn.discordapp.com/embed/avatars/{}.png", (id >> 22) % 6),
            };
            let Some(bytes) = recognition::download(&url) else {
                crate::log(&format!("plugins: avatar {id} could not be downloaded"));
                return settle(id, Avatar::Failed(std::time::Instant::now()));
            };
            let path = intern(format!("equicord/avatars/{id}.png"));
            artwork::add(path, Vec::leak(bytes));
            settle(id, Avatar::Ready(path));
            match redraw_view() {
                Ok(()) | Err(ViewRefusal::NotOpen) => {}
                Err(refused) => crate::log(&format!(
                    "plugins: avatar {id} is ready but the modal was not redrawn: {}",
                    refused.describe()
                )),
            }
        });
    }
    if let Some(user) = users::get(id) {
        download(id, user["avatar"].as_str().map(str::to_owned));
        return None;
    }
    let request = serde_json::json!({ "method": "GET", "path": format!("/users/{id}/profile") }).to_string();
    rest::send(&request, move |result| {
        // Discord refuses profiles of users you share no server with; those get the default avatar.
        let user = match result {
            Ok(response) if response.status == 200 => serde_json::from_str::<Value>(&response.text).unwrap_or_default(),
            Ok(response) if refuses(response.status) => {
                REFUSED.lock().unwrap_or_else(|err| err.into_inner()).insert(id);
                Value::Null
            }
            failed => {
                let reason = failed.map_or_else(|err| err, |response| format!("status {}", response.status));
                crate::log(&format!("plugins: avatar {id} lookup failed: {reason}"));
                return settle(id, Avatar::Failed(std::time::Instant::now()));
            }
        };
        download(id, user["user"]["avatar"].as_str().map(str::to_owned));
    });
    None
}

#[cfg(not(windows))]
fn avatar(_id: u64) -> Option<&'static str> {
    None
}

// The Mana button only catches the click and hover; the bare icon is drawn over it.
// It is wider than the icon, so center it to keep its tooltip over the icon.
fn overlay(g: &Gpui, button: Div, icon: Div) -> Div {
    let button = g.style(g.flex(button), |style| {
        style.put(style.layout.align_items, CENTER);
        style.put(style.layout.justify_content, CENTER);
        style.put(style.layout.position, 1u8);
        style.px::<4>(style.layout.inset, 0.0);
        style.put(style.layout.overflow, [2u8; 2]);
        style.put(style.layout.opacity, 1u32);
        style.put(style.layout.opacity + 4, 0.0f32);
    });
    let area = g.style(g.div(), |style| style.px::<2>(style.layout.size, 20.0));
    g.child(g.child(area, button), icon)
}

fn chip(g: &Gpui, text: &'static str) -> Div {
    let chip = g.style(g.flex(g.div()), |style| {
        style.px::<4>(style.layout.padding, 4.0);
        style.px::<1>(style.layout.padding + 8, 10.0);
        style.px::<1>(style.layout.padding + 24, 10.0);
        style.px::<4>(style.layout.corner_radii, 12.0);
        style.border();
    });
    g.child(chip, g.text(text, 12.0, 0.0, TEXT))
}

fn set(name: &'static str, enabled: bool) {
    let Some(plugin) = plugins::all().into_iter().find(|plugin| plugin.name == name) else {
        return;
    };
    settings_model::set(&plugin.key(), enabled);
    if plugin.restart_needed {
        RESTART.store(true, Ordering::Relaxed);
    }
}

fn disable_all() {
    for plugin in plugins::all()
        .into_iter()
        .filter(|plugin| !plugin.required && plugin.enabled())
    {
        set(plugin.name, false);
    }
}

fn change(key: &str, value: impl FnOnce(&Setting) -> Option<Value>) {
    let all = plugins::all();
    let Some(setting) = all
        .iter()
        .flat_map(|plugin| plugin.settings)
        .find(|setting| setting.key == key)
    else {
        return;
    };
    if let Some(value) = value(setting).filter(|value| setting.accepts(value)) {
        settings_model::put(key, value);
        if setting.restart_needed {
            RESTART.store(true, Ordering::Relaxed);
        }
    }
}

// Button arguments are "<key> <choice index>" or "<key> <step>".
fn choose(arg: &'static str) {
    let Some((key, index)) = arg.rsplit_once(' ') else {
        return;
    };
    change(key, |setting| {
        Some(setting.choices.list().get(index.parse::<usize>().ok()?)?.value.value())
    });
}

fn step(arg: &'static str) {
    let Some((key, step)) = arg.rsplit_once(' ') else {
        return;
    };
    change(key, |setting| {
        Some(Value::from(setting.value().as_f64()? + step.parse::<f64>().ok()?))
    });
}

fn reset_all(arg: &'static str) {
    let Some(plugin) = plugins::all()
        .into_iter()
        .find(|plugin| Some(plugin.name) == arg.strip_suffix(" defaults"))
    else {
        return;
    };
    for setting in plugin.settings {
        change(setting.key, |setting| Some(setting.default.value()));
    }
}

fn reset(arg: &'static str) {
    let Some((key, _)) = arg.rsplit_once(' ') else { return };
    change(key, |setting| Some(setting.default.value()));
}

fn paste(arg: &'static str) {
    let Some((key, _)) = arg.rsplit_once(' ') else { return };
    let text = Gpui.clipboard_text();
    change(key, |_| text.map(|text| Value::from(text.trim())));
}

fn edit(key: &'static str, text: &str) {
    change(key, |setting| match setting.default {
        Literal::Number(_) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(Value::from),
        _ => Some(Value::from(text)),
    });
}

fn info(name: &'static str) -> (&'static str, &'static str) {
    let Some(plugin) = plugins::all().into_iter().find(|plugin| plugin.name == name) else {
        return (name, "");
    };
    let authors: Vec<&str> = plugin.authors.iter().map(|dev| dev.name).collect();
    let mut message = format!("{}\n\nAuthors: {}", plugin.description, authors.join(", "));
    if plugin.required {
        message.push_str("\n\nThis plugin is required.");
    } else if plugin.restart_needed {
        message.push_str("\n\nChanges to this plugin need a restart.");
    }
    (name, intern(message))
}

fn row(g: &Gpui, gap: f32, justify: u8) -> Div {
    g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, gap);
        style.put(style.layout.align_items, CENTER);
        style.put(style.layout.justify_content, justify);
    })
}

// Two equal columns with a 16px gutter, like Equicord's grid.
pub(super) fn halves(g: &Gpui, left: Div, right: Div) -> Div {
    let cell = |content: Div, edge: usize| {
        let cell = g.style(g.div(), |style| {
            style.width(0.5);
            style.px::<1>(style.layout.padding + edge, 8.0);
        });
        g.child(cell, content)
    };
    g.child(g.child(g.flex(g.div()), cell(left, 8)), cell(right, 24))
}

fn stat(g: &Gpui, label: &'static str, value: &'static str) -> Div {
    let section = g.style(g.stack(4.0), |style| style.put(style.layout.align_items, CENTER));
    g.child(
        g.child(section, g.text(label, 14.0, 600.0, TEXT)),
        g.text(value, 20.0, 700.0, TEXT),
    )
}

fn tile(g: &Gpui, sections: &[(&'static str, &'static str)]) -> Div {
    let mut content = row(g, 10.0, SPACE_EVENLY);
    for (i, &(label, value)) in sections.iter().enumerate() {
        if i > 0 {
            let divider = g.style(g.div(), |style| {
                style.px::<1>(style.layout.size, 1.0);
                style.px::<1>(style.layout.size + 8, 40.0);
                style.background([0.65, 0.05, 0.65, 0.18]);
            });
            content = g.child(content, divider);
        }
        content = g.child(content, stat(g, label, value));
    }
    g.child(g.card(0.0, 12.0, SURFACE, true), content)
}

pub(super) fn card(g: &Gpui, plugin: &'static Plugin) -> Div {
    // The Mana switch draws about 9px left of its box.
    // The Mana button only catches the click; the bare icon is drawn over it.
    let settings = plugin.settings.iter().any(|setting| !setting.hidden);
    let id = intern(format!("{}-info", plugin.name));
    let icon = g.hover_icon(
        if settings {
            "icons/Settings.svg"
        } else {
            "icons/CircleInformation.svg"
        },
        20.0,
        ICON,
        TEXT,
    );
    let button = g.modal_button(|| g.div(), id, plugin.name, modal);
    let button = if button.is_none() && !settings {
        g.info_button(|| g.div(), id, plugin.name, info)
    } else {
        button
    };
    let icon = match button {
        Some(button) => overlay(g, button, icon),
        None => icon,
    };
    // The switch keeps empty room on its left, so the icon moves toward it instead.
    let icon = g.style(icon, |style| style.px::<1>(style.layout.inset + 24, 7.0));
    let controls = g.child(row(g, 0.0, START), icon);
    let change: fn(&'static str, bool) = if plugin.required { |_, _| {} } else { set };
    let controls = g.child(controls, g.switch_row(plugin.name, "", "", plugin.enabled(), change));
    let header = g.style(row(g, 8.0, SPACE_BETWEEN), |style| {
        style.px::<1>(style.layout.size + 8, 24.0)
    });
    let header = g.child(g.child(header, g.text(plugin.name, 16.0, 700.0, TEXT)), controls);
    let note = g.style(g.text(plugin.description, 13.0, 0.0, MUTED), |style| {
        style.px::<1>(style.layout.line_height, 16.25);
        style.px::<1>(style.layout.size + 8, 34.0);
        style.put(style.layout.overflow, [2u8; 2]); // Hidden in both axes.
    });
    let card = g.child(g.child(g.card(6.0, 12.0, SURFACE, true), header), note);
    if !plugin.required {
        return card;
    }
    g.style(card, |style| {
        style.put(style.layout.opacity, 1u32);
        style.put(style.layout.opacity + 4, 0.6f32);
    })
}

fn shown(plugin: &Plugin, enabled: bool, search: &str, status: &str, tags: &[&str]) -> bool {
    let state = match status {
        SHOW_ENABLED => enabled,
        SHOW_DISABLED => !enabled,
        SHOW_USERPLUGINS => plugin.userplugin,
        _ => true,
    };
    if !state || tags.iter().any(|tag| !plugin.tags.contains(tag)) {
        return false;
    }
    let search = search.to_lowercase();
    let acronym: String = plugin.name.chars().filter(char::is_ascii_uppercase).collect();
    search.is_empty()
        || plugin
            .name
            .to_lowercase()
            .contains(&search.split_whitespace().collect::<String>())
        || acronym.to_lowercase().contains(&search)
        || plugin.description.to_lowercase().contains(&search)
}

fn grid(g: &Gpui, mut page: Div, required: bool) -> Div {
    let search = SEARCH.lock().unwrap_or_else(|err| err.into_inner()).clone();
    let status = *STATUS.lock().unwrap_or_else(|err| err.into_inner());
    let tags = TAGS.lock().unwrap_or_else(|err| err.into_inner()).clone();
    let plugins: Vec<_> = plugins::all()
        .into_iter()
        .filter(|plugin| plugin.required == required && shown(plugin, plugin.enabled(), &search, status, &tags))
        .collect();
    if plugins.is_empty() {
        return g.child(page, g.text("No plugins meet the search criteria.", 14.0, 0.0, MUTED));
    }
    for pair in plugins.chunks(2) {
        let right = pair.get(1).map_or_else(|| g.div(), |plugin| card(g, plugin));
        page = g.child(page, halves(g, card(g, pair[0]), right));
    }
    page
}

fn management(g: &Gpui, enabled: usize) -> Div {
    let card = g.card(4.0, 16.0, SURFACE, true);
    if RESTART.load(Ordering::Relaxed) {
        let card = g.child(card, g.text("Restart required!", 16.0, 700.0, TEXT));
        let card = g.child(
            card,
            g.text("Restart now to apply new plugins and their settings", 14.0, 0.0, MUTED),
        );
        return g.child(
            card,
            g.button(row(g, 0.0, START), "Restart", PRIMARY, relaunch::request),
        );
    }
    let card = g.child(card, g.text("Plugin Management", 16.0, 700.0, TEXT));
    let card = g.child(
        card,
        g.text(
            "Press the cog wheel or info icon to get more info on a plugin",
            14.0,
            0.0,
            MUTED,
        ),
    );
    let card = g.child(
        card,
        g.text(
            "Plugins with a cog wheel have settings you can modify!",
            14.0,
            0.0,
            MUTED,
        ),
    );
    if enabled == 0 {
        return card;
    }
    g.child(
        card,
        g.button(row(g, 0.0, FLEX_END), "Disable All Plugins", DANGER, disable_all),
    )
}

fn setting_row(g: &Gpui, setting: &'static Setting) -> Div {
    let value = setting.value();
    if setting.choices.list().is_empty() && matches!(setting.default, Literal::Bool(_)) {
        let checked = value.as_bool().unwrap_or_default();
        let locked = setting.requires.is_some_and(|key| {
            !plugins::all()
                .iter()
                .flat_map(|plugin| plugin.settings)
                .any(|other| other.key == key && other.value() == true)
        });
        let switch = g.switch_row(
            setting.key,
            setting.label,
            setting.description,
            checked,
            if locked {
                |_, _| {}
            } else {
                |key, checked| {
                    change(key, |_| Some(Value::Bool(checked)));
                }
            },
        );
        if !locked {
            return switch;
        }
        return g.style(switch, |style| {
            style.put(style.layout.opacity, 1u32);
            style.put(style.layout.opacity + 4, 0.6f32);
        });
    }
    let mut content = g.child(g.stack(8.0), g.text(setting.label, 16.0, 600.0, TEXT));
    if !setting.description.is_empty() {
        content = g.child(content, g.text(setting.description, 14.0, 0.0, MUTED));
    }
    let mut controls = row(g, 8.0, START);
    for (index, choice) in setting.choices.list().iter().enumerate() {
        let variant = if choice.value.is(&value) { PRIMARY } else { SECONDARY };
        let arg = intern(format!("{} {index}", setting.key));
        controls = g.child(controls, g.button_for(g.div(), arg, choice.label, variant, choose));
    }
    if setting.choices.list().is_empty() {
        let (text, number) = match &value {
            Value::String(text) if text.is_empty() => ("None".to_owned(), false),
            Value::String(text) => (text.clone(), false),
            other => (other.as_f64().unwrap_or_default().to_string(), true),
        };
        let button = |label, action: &str, click| {
            g.button_for(
                g.div(),
                intern(format!("{} {action}", setting.key)),
                label,
                SECONDARY,
                click,
            )
        };
        let input = || {
            g.style(g.div(), |style| {
                style.put(style.layout.flex_grow, (u64::from(1.0f32.to_bits()) << 32) | 1);
            })
        };
        if let Some(input) = g.text_input(input, setting.key, value.as_str().unwrap_or(&text), "", edit) {
            controls = g.child(controls, input);
        } else if number {
            controls = g.child(controls, button("-", "-1", step));
            controls = g.child(controls, g.text(intern(text), 14.0, 0.0, TEXT));
            controls = g.child(controls, button("+", "1", step));
        } else {
            controls = g.child(controls, g.text(intern(text), 14.0, 0.0, TEXT));
            if g.can_paste() {
                controls = g.child(controls, button("Paste", "paste", paste));
            }
        }
        controls = g.child(controls, button("Reset", "reset", reset));
    }
    g.child(content, controls)
}

// The body of Phoenix's modal for a plugin, laid out like Equicord's PluginModal.
fn modal(g: &Gpui, name: &'static str) -> Div {
    let Some(plugin) = plugins::all().into_iter().find(|plugin| plugin.name == name) else {
        return g.div();
    };
    let mut about = g.child(g.stack(8.0), g.text(plugin.description, 14.0, 0.0, TEXT));
    if plugin.required {
        about = g.child(about, g.text("This plugin is required.", 14.0, 0.0, MUTED));
    } else if plugin.restart_needed {
        about = g.child(
            about,
            g.text("Changes to this plugin need a restart.", 14.0, 0.0, MUTED),
        );
    }
    if !plugin.tags.is_empty() {
        about = g.child(
            about,
            plugin
                .tags
                .iter()
                .fold(row(g, 6.0, START), |tags, tag| g.child(tags, chip(g, tag))),
        );
    }
    let mut body = g.child(g.stack(16.0), about);
    if !plugin.authors.is_empty() {
        let avatars = plugin.authors.iter().fold(row(g, 2.0, START), |avatars, author| {
            let image = (author.id != 0)
                .then(|| {
                    g.native_avatar(author.id, author.name, 1)
                        .or_else(|| avatar(author.id).map(|path| g.rounded_image(path, 20.0)))
                })
                .flatten();
            match image {
                Some(image) => {
                    let id = intern(format!("{name}-author-{}", author.id));
                    let refused = REFUSED
                        .lock()
                        .unwrap_or_else(|err| err.into_inner())
                        .contains(&author.id);
                    let image = match (!refused)
                        .then(|| g.profile_button(|| g.div(), id, author.name, author.id))
                        .flatten()
                    {
                        Some(button) => overlay(g, button, image),
                        None => image,
                    };
                    g.child(avatars, image)
                }
                None => avatars,
            }
        });
        body = g.child(
            body,
            g.child(g.child(g.stack(6.0), g.text("Authors", 16.0, 700.0, TEXT)), avatars),
        );
    }
    let mut settings = g.child(g.stack(8.0), g.text("Settings", 16.0, 700.0, TEXT));
    let visible: Vec<_> = plugin.settings.iter().filter(|setting| !setting.hidden).collect();
    if visible.is_empty() {
        return g.child(
            body,
            g.child(
                settings,
                g.text("There are no settings for this plugin.", 14.0, 0.0, MUTED),
            ),
        );
    }
    for setting in visible {
        settings = g.child(settings, setting_row(g, setting));
    }
    let reset = g.button_for(
        row(g, 0.0, START),
        intern(format!("{name} defaults")),
        "Reset",
        DANGER,
        reset_all,
    );
    g.child(g.child(body, settings), reset)
}

pub fn render(g: &Gpui) -> Div {
    let plugins = plugins::all();
    let count = |n: usize| intern(n.to_string());
    let enabled = plugins
        .iter()
        .filter(|plugin| !plugin.required && plugin.enabled())
        .count();
    let user = plugins.iter().filter(|plugin| plugin.userplugin).count();
    let page = g.child(g.stack(16.0), management(g, enabled));
    let stats = halves(
        g,
        tile(
            g,
            &[
                ("Enabled Plugins", count(enabled)),
                ("Total Plugins", count(plugins.len())),
            ],
        ),
        tile(g, &[("Total Userplugins", count(user))]),
    );
    let page = g.child(page, stats);
    let mut filters = g.child(g.stack(8.0), g.text("Filters", 16.0, 700.0, TEXT));
    let search = SEARCH.lock().unwrap_or_else(|err| err.into_inner()).clone();
    if let Some(input) = g.text_input(
        || g.div(),
        "plugin-search",
        &search,
        "Search for a plugin...",
        |_, text| {
            *SEARCH.lock().unwrap_or_else(|err| err.into_inner()) = text.to_owned();
        },
    ) {
        filters = g.child(filters, input);
    }
    let statuses = &STATUSES[..if user > 0 { 4 } else { 3 }];
    let tags: BTreeSet<&'static str> = plugins.iter().flat_map(|plugin| plugin.tags).copied().collect();
    let tags: Vec<Choice> = tags
        .into_iter()
        .map(|tag| Choice {
            label: tag,
            value: tag,
            icon: None,
        })
        .collect();
    let status = *STATUS.lock().unwrap_or_else(|err| err.into_inner());
    let picked = TAGS.lock().unwrap_or_else(|err| err.into_inner()).clone();
    let controls = halves(
        g,
        g.select("plugin-status", statuses, status, false, |status| {
            *STATUS.lock().unwrap_or_else(|err| err.into_inner()) = status;
        }),
        g.select_many("plugin-tags", &tags, &picked, "Filter by Tags", |tag| {
            let mut tags = TAGS.lock().unwrap_or_else(|err| err.into_inner());
            match tags.iter().position(|&picked| picked == tag) {
                Some(index) => {
                    tags.remove(index);
                }
                None => tags.push(tag),
            }
        }),
    );
    let page = g.child(page, g.child(filters, controls));
    let page = grid(g, g.child(page, g.text("Plugins", 16.0, 700.0, TEXT)), false);
    let page = g.child(
        g.child(page, g.divider()),
        g.text("Required Plugins", 16.0, 700.0, TEXT),
    );
    g.center(grid(g, page, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn an_avatar_is_asked_for_once_and_again_only_a_minute_after_it_failed() {
        let now = std::time::Instant::now();
        assert!(wanted(None, now));
        assert!(!wanted(Some(&Avatar::Loading), now));
        assert!(!wanted(Some(&Avatar::Ready("equicord/avatars/1.png")), now));
        assert!(!wanted(
            Some(&Avatar::Failed(now)),
            now + RETRY - std::time::Duration::from_secs(1)
        ));
        assert!(wanted(Some(&Avatar::Failed(now)), now + RETRY));
    }

    #[cfg(windows)]
    #[test]
    fn only_a_profile_discord_will_not_show_is_refused() {
        assert_eq!([403, 404].map(refuses), [true, true]);
        assert_eq!([200, 401, 429, 500, 503].map(refuses), [false; 5]);
    }

    const PLUGIN: Plugin = Plugin {
        name: "BetterFolders",
        description: "Shows server folders in a sidebar",
        tags: &["Servers", "Organisation"],
        ..Plugin::DEFAULT
    };

    #[test]
    fn search_matches_name_acronym_and_description() {
        for search in ["", "better", "Better Folders", "bf", "SIDEBAR", "server folders"] {
            assert!(shown(&PLUGIN, true, search, SHOW_ALL, &[]), "{search}");
        }
        for search in ["bfx", "folders better", "Servers"] {
            assert!(!shown(&PLUGIN, true, search, SHOW_ALL, &[]), "{search}");
        }
    }

    #[test]
    fn status_and_tag_filter() {
        let user = Plugin {
            userplugin: true,
            ..PLUGIN
        };
        assert!(shown(&PLUGIN, true, "", SHOW_ENABLED, &[]));
        assert!(!shown(&PLUGIN, false, "", SHOW_ENABLED, &[]));
        assert!(shown(&PLUGIN, false, "", SHOW_DISABLED, &[]));
        assert!(!shown(&PLUGIN, true, "", SHOW_DISABLED, &[]));
        assert!(!shown(&PLUGIN, true, "", SHOW_USERPLUGINS, &[]));
        assert!(shown(&user, false, "", SHOW_USERPLUGINS, &[]));
        assert!(shown(&PLUGIN, true, "", SHOW_ALL, &["Servers"]));
        assert!(shown(&PLUGIN, true, "", SHOW_ALL, &["Servers", "Organisation"]));
        assert!(!shown(&PLUGIN, true, "", SHOW_ALL, &["Chat"]));
        assert!(!shown(&PLUGIN, true, "", SHOW_ALL, &["Servers", "Chat"]));
        assert!(!shown(&PLUGIN, true, "zzz", SHOW_ALL, &["Servers"]));
    }
}
