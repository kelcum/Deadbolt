use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde_json::Value;

use crate::api::settings_model::{self, Literal, Setting};
use crate::components::gpui::{Div, Gpui};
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

const CF_UNICODETEXT: u32 = 13;

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(owner: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut c_void;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalLock(memory: *mut c_void) -> *const u16;
    fn GlobalUnlock(memory: *mut c_void) -> i32;
    fn GlobalSize(memory: *mut c_void) -> usize;
}

static RESTART: AtomicBool = AtomicBool::new(false);
static OPEN: Mutex<Option<&'static str>> = Mutex::new(None);

// Native text borrows its string for as long as Phoenix keeps the element.
fn intern(text: String) -> &'static str {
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

fn set(name: &'static str, enabled: bool) {
    let Some(plugin) = plugins::all().into_iter().find(|plugin| plugin.name == name) else { return };
    settings_model::set(&plugin.key(), enabled);
    if plugin.restart_needed {
        RESTART.store(true, Ordering::Relaxed);
    }
}

fn disable_all() {
    for plugin in plugins::all().into_iter().filter(|plugin| !plugin.required && plugin.enabled()) {
        set(plugin.name, false);
    }
}

fn open(name: Option<&'static str>) {
    if let Ok(mut slot) = OPEN.lock() {
        *slot = name;
    }
}

fn change(key: &str, value: impl FnOnce(&Setting) -> Option<Value>) {
    let all = plugins::all();
    let Some(setting) = all.iter().flat_map(|plugin| plugin.settings).find(|setting| setting.key == key) else { return };
    if let Some(value) = value(setting) {
        settings_model::put(key, value);
        if setting.restart_needed {
            RESTART.store(true, Ordering::Relaxed);
        }
    }
}

// Button arguments are "<key> <choice index>" or "<key> <step>".
fn choose(arg: &'static str) {
    let Some((key, index)) = arg.rsplit_once(' ') else { return };
    change(key, |setting| Some(setting.choices.get(index.parse::<usize>().ok()?)?.value.value()));
}

fn step(arg: &'static str) {
    let Some((key, step)) = arg.rsplit_once(' ') else { return };
    change(key, |setting| Some(Value::from(setting.value().as_f64()? + step.parse::<f64>().ok()?)));
}

fn reset(arg: &'static str) {
    let Some((key, _)) = arg.rsplit_once(' ') else { return };
    change(key, |setting| Some(setting.default.value()));
}

fn paste(arg: &'static str) {
    let Some((key, _)) = arg.rsplit_once(' ') else { return };
    // SAFETY: the clipboard owns the block, and it is only read between lock and unlock.
    let text = unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return;
        }
        let memory = GetClipboardData(CF_UNICODETEXT);
        let units = if memory.is_null() { std::ptr::null() } else { GlobalLock(memory) };
        let text = (!units.is_null()).then(|| {
            let units = std::slice::from_raw_parts(units, GlobalSize(memory) / 2);
            let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            GlobalUnlock(memory);
            text
        });
        CloseClipboard();
        text
    };
    change(key, |_| text.map(|text| Value::from(text.trim())));
}

fn info(name: &'static str) -> (&'static str, &'static str) {
    let Some(plugin) = plugins::all().into_iter().find(|plugin| plugin.name == name) else { return (name, "") };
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
fn halves(g: &Gpui, left: Div, right: Div) -> Div {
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
    g.child(g.child(section, g.text(label, 14.0, 600.0, TEXT)), g.text(value, 20.0, 700.0, TEXT))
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

fn card(g: &Gpui, plugin: &'static Plugin) -> Div {
    // The Mana switch draws about 9px left of its box.
    // The Mana button only catches the click; the bare icon is drawn over it.
    let overlay = |button: Div, icon: Div| {
        let button = g.style(button, |style| {
            style.put(style.layout.position, 1u8);
            style.px::<4>(style.layout.inset, 0.0);
            style.put(style.layout.overflow, [2u8; 2]);
            style.put(style.layout.opacity, 1u32);
            style.put(style.layout.opacity + 4, 0.0f32);
        });
        let area = g.style(g.div(), |style| style.px::<2>(style.layout.size, 20.0));
        g.child(g.child(area, button), icon)
    };
    let icon = if plugin.settings.iter().any(|setting| !setting.hidden) {
        let arg = intern(format!("{} settings", plugin.name));
        let button = g.button_for(g.div(), arg, "\u{2003}", SECONDARY, |arg| open(arg.strip_suffix(" settings")));
        overlay(button, g.icon("icons/Settings.svg", 20.0, ICON))
    } else {
        let icon = g.icon("icons/CircleInformation.svg", 20.0, ICON);
        let id = intern(format!("{}-info", plugin.name));
        match g.info_button(g.div(), id, plugin.name, info) {
            Some(button) => overlay(button, icon),
            None => icon,
        }
    };
    let controls = g.child(row(g, 18.0, START), icon);
    let change: fn(&'static str, bool) = if plugin.required { |_, _| {} } else { set };
    let controls = g.child(controls, g.switch_row(plugin.name, "", "", plugin.enabled(), change));
    let header = g.style(row(g, 8.0, SPACE_BETWEEN), |style| style.px::<1>(style.layout.size + 8, 24.0));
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

fn grid(g: &Gpui, mut page: Div, required: bool) -> Div {
    let plugins: Vec<_> = plugins::all().into_iter().filter(|plugin| plugin.required == required).collect();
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
        let card = g.child(card, g.text("Restart now to apply new plugins and their settings", 14.0, 0.0, MUTED));
        return g.child(card, g.button(row(g, 0.0, START), "Restart", PRIMARY, relaunch::request));
    }
    let card = g.child(card, g.text("Plugin Management", 16.0, 700.0, TEXT));
    let card = g.child(card, g.text("Press the cog wheel or info icon to get more info on a plugin", 14.0, 0.0, MUTED));
    let card = g.child(card, g.text("Plugins with a cog wheel have settings you can modify!", 14.0, 0.0, MUTED));
    if enabled == 0 {
        return card;
    }
    g.child(card, g.button(row(g, 0.0, FLEX_END), "Disable All Plugins", DANGER, disable_all))
}

fn setting_row(g: &Gpui, setting: &'static Setting) -> Div {
    let value = setting.value();
    if setting.choices.is_empty() && matches!(setting.default, Literal::Bool(_)) {
        let checked = value.as_bool().unwrap_or_default();
        return g.switch_row(setting.key, setting.label, setting.description, checked, |key, checked| {
            change(key, |_| Some(Value::Bool(checked)));
        });
    }
    let mut content = g.child(g.stack(8.0), g.text(setting.label, 16.0, 600.0, TEXT));
    if !setting.description.is_empty() {
        content = g.child(content, g.text(setting.description, 14.0, 0.0, MUTED));
    }
    let mut controls = row(g, 8.0, START);
    for (index, choice) in setting.choices.iter().enumerate() {
        let variant = if choice.value.is(&value) { PRIMARY } else { SECONDARY };
        let arg = intern(format!("{} {index}", setting.key));
        controls = g.child(controls, g.button_for(g.div(), arg, choice.label, variant, choose));
    }
    if setting.choices.is_empty() {
        let (text, number) = match &value {
            Value::String(text) if text.is_empty() => ("None".to_owned(), false),
            Value::String(text) => (text.clone(), false),
            other => (other.as_f64().unwrap_or_default().to_string(), true),
        };
        let shown = g.text(intern(text), 14.0, 0.0, TEXT);
        let button = |label, action: &str, click| {
            g.button_for(g.div(), intern(format!("{} {action}", setting.key)), label, SECONDARY, click)
        };
        if number {
            controls = g.child(controls, button("-", "-1", step));
            controls = g.child(controls, shown);
            controls = g.child(controls, button("+", "1", step));
        } else {
            controls = g.child(controls, shown);
            controls = g.child(controls, button("Paste", "paste", paste));
        }
        controls = g.child(controls, button("Reset", "reset", reset));
    }
    g.child(content, controls)
}

fn details(g: &Gpui, plugin: &'static Plugin) -> Div {
    let mut page = g.child(g.stack(16.0), g.button(row(g, 0.0, START), "Back", SECONDARY, || open(None)));
    page = g.child(page, g.text(plugin.name, 20.0, 700.0, TEXT));
    page = g.child(page, g.text(plugin.description, 14.0, 0.0, MUTED));
    if !plugin.authors.is_empty() {
        let names: Vec<_> = plugin.authors.iter().map(|author| author.name).collect();
        page = g.child(page, g.text(intern(names.join(", ")), 14.0, 0.0, MUTED));
    }
    page = g.child(page, g.divider());
    for setting in plugin.settings.iter().filter(|setting| !setting.hidden) {
        page = g.child(page, setting_row(g, setting));
    }
    g.center(page)
}

pub fn render(g: &Gpui) -> Div {
    let plugins = plugins::all();
    let name = OPEN.lock().ok().and_then(|name| *name);
    if let Some(plugin) = plugins.iter().find(|plugin| Some(plugin.name) == name) {
        return details(g, plugin);
    }
    let count = |n: usize| intern(n.to_string());
    let enabled = plugins.iter().filter(|plugin| !plugin.required && plugin.enabled()).count();
    let user = plugins.iter().filter(|plugin| plugin.userplugin).count();
    let page = g.child(g.stack(16.0), management(g, enabled));
    let stats = halves(
        g,
        tile(g, &[("Enabled Plugins", count(enabled)), ("Total Plugins", count(plugins.len()))]),
        tile(g, &[("Total Userplugins", count(user))]),
    );
    let page = g.child(page, stats);
    let page = grid(g, g.child(page, g.text("Plugins", 16.0, 700.0, TEXT)), false);
    let page = g.child(g.child(page, g.divider()), g.text("Required Plugins", 16.0, 700.0, TEXT));
    g.center(grid(g, page, true))
}
