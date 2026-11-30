use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::api::settings_model;
use crate::components::gpui::{Div, Gpui};
use crate::patches::relaunch;
use crate::plugins::{Plugin, PLUGINS};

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
const DANGER: u8 = 2;

static RESTART: AtomicBool = AtomicBool::new(false);

fn set(name: &'static str, enabled: bool) {
    let Some(plugin) = PLUGINS.iter().find(|plugin| plugin.name == name) else { return };
    settings_model::set(&plugin.key(), enabled);
    if plugin.restart_needed {
        RESTART.store(true, Ordering::Relaxed);
    }
}

fn disable_all() {
    for plugin in PLUGINS.iter().filter(|plugin| !plugin.required && plugin.enabled()) {
        set(plugin.name, false);
    }
}

// Native text borrows its string, so counts come from a fixed table.
fn count(n: usize) -> &'static str {
    static COUNTS: OnceLock<Vec<String>> = OnceLock::new();
    &COUNTS.get_or_init(|| (0..=PLUGINS.len()).map(|n| n.to_string()).collect())[n]
}

// Modal ids and bodies are borrowed by native strings as well.
fn details(name: &str) -> &'static (String, String) {
    static DETAILS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    let details = DETAILS.get_or_init(|| PLUGINS.iter().map(|plugin| {
        let authors: Vec<&str> = plugin.authors.iter().map(|dev| dev.name).collect();
        let mut message = format!("{}\n\nAuthors: {}", plugin.description, authors.join(", "));
        if plugin.required {
            message.push_str("\n\nThis plugin is required.");
        } else if plugin.restart_needed {
            message.push_str("\n\nChanges to this plugin need a restart.");
        }
        (format!("{}-info", plugin.name), message)
    }).collect());
    &details[PLUGINS.iter().position(|plugin| plugin.name == name).unwrap_or_default()]
}

fn info(name: &'static str) -> (&'static str, &'static str) {
    (name, &details(name).1)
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
    let icon = g.icon("icons/CircleInformation.svg", 20.0, ICON);
    let icon = match g.info_button(g.div(), &details(plugin.name).0, plugin.name, info) {
        Some(button) => {
            // The Mana button only catches the click; the bare icon is drawn over it.
            let button = g.style(button, |style| {
                style.put(style.layout.position, 1u8);
                style.px::<4>(style.layout.inset, 0.0);
                style.put(style.layout.overflow, [2u8; 2]);
                style.put(style.layout.opacity, 1u32);
                style.put(style.layout.opacity + 4, 0.0f32);
            });
            let area = g.style(g.div(), |style| style.px::<2>(style.layout.size, 20.0));
            g.child(g.child(area, button), icon)
        }
        None => icon,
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
    let plugins: Vec<&'static Plugin> = PLUGINS.iter().filter(|plugin| plugin.required == required).collect();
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

pub fn render(g: &Gpui) -> Div {
    let enabled = PLUGINS.iter().filter(|plugin| !plugin.required && plugin.enabled()).count();
    let page = g.child(g.stack(16.0), management(g, enabled));
    let stats = halves(
        g,
        tile(g, &[("Enabled Plugins", count(enabled)), ("Total Plugins", count(PLUGINS.len()))]),
        tile(g, &[("Total Userplugins", count(0))]),
    );
    let page = g.child(page, stats);
    let page = grid(g, g.child(page, g.text("Plugins", 16.0, 700.0, TEXT)), false);
    let page = g.child(g.child(page, g.divider()), g.text("Required Plugins", 16.0, 700.0, TEXT));
    g.center(grid(g, page, true))
}
