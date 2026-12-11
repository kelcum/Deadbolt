// Native GPUI Themes & QuickCSS Settings tab matching original Equicord's ThemesTab:
// Local Themes (.theme.css / .css with header metadata), Built-in Presets, Online Themes
// (themeLinks), QuickCSS editor/controls, and Plugin Stylesheets.

use std::ffi::OsStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::plugins::{halves, intern};
use crate::api::{notifications, settings_model, styles};
use crate::components::gpui::{Div, Gpui, SharedString};
use crate::plugins::natives;

const DEFAULT_SURFACE: [f32; 4] = [0.65, 0.08, 0.52, 0.05];
const DEFAULT_TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const DEFAULT_MUTED: [f32; 4] = [0.0, 0.0, 0.86, 1.0];

const START: u8 = 0;
const CENTER: u8 = 4;
const SPACE_BETWEEN: u8 = 6;

const PRIMARY: u8 = 0;
const SECONDARY: u8 = 1;
const DANGER: u8 = 2;
const SMALL: u8 = 1;

static NEW_LINK: Mutex<String> = Mutex::new(String::new());
static QUICK_CSS_DRAFT: Mutex<Option<String>> = Mutex::new(None);
static QUICK_CSS_REV: AtomicU64 = AtomicU64::new(u64::MAX);
static ARMED_DELETE: Mutex<Option<String>> = Mutex::new(None);
static RENDER_CACHE: Mutex<Option<(u64, styles::ThemePalette, Vec<styles::ThemeMeta>)>> = Mutex::new(None);

fn cached_theme_state() -> (styles::ThemePalette, Vec<styles::ThemeMeta>) {
    let rev = styles::theme_revision();
    let mut cache = RENDER_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_rev, ref palette, ref metas)) = *cache {
        if cached_rev == rev {
            return (palette.clone(), metas.clone());
        }
    }
    let palette = styles::active_palette();
    let metas = styles::list_theme_metas();
    *cache = Some((rev, palette.clone(), metas.clone()));
    (palette, metas)
}

fn reload_themes(_: &'static str) {
    styles::reload_themes();
    *RENDER_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    QUICK_CSS_REV.store(u64::MAX, Ordering::Relaxed);
    notifications::show_with_kind("Reloaded themes & QuickCSS.", 1);
}

fn open_themes_folder(_: &'static str) {
    let dir = styles::themes_dir_path();
    let _ = std::fs::create_dir_all(&dir);
    super::equicord::open(dir.as_os_str());
}

pub(crate) fn open_quick_css_file(_: &'static str) {
    let path = styles::quick_css_file_path();
    if !path.exists() {
        let _ = styles::set_quick_css(
            "/* Equicord QuickCSS — CSS variables like --background-primary and --brand-500 apply live. */\n:root {\n}\n",
        );
    }
    super::equicord::open(path.as_os_str());
}

fn sync_online(_: &'static str) {
    styles::sync_online_themes_async();
    notifications::show_with_kind("Syncing online themes in background...", 1);
}

fn disable_all(_: &'static str) {
    styles::disable_all_themes();
    notifications::show_with_kind("Disabled all local themes.", 1);
}

fn toggle_quick_css(_: &'static str, enabled: bool) {
    settings_model::set("useQuickCss", enabled);
}

fn edit_quick_css(_: &'static str, text: &str) {
    *QUICK_CSS_DRAFT.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.to_owned());
    let _ = styles::set_quick_css(text);
    QUICK_CSS_REV.store(styles::theme_revision(), Ordering::Relaxed);
}

fn paste_quick_css(_: &'static str) {
    let text = Gpui.clipboard_text().or_else(|| {
        natives::call("readClipboard", &serde_json::json!([]))
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
    });
    let Some(css) = text.filter(|s| !s.trim().is_empty()) else {
        notifications::show_with_kind("Clipboard is empty.", 2);
        return;
    };
    match styles::set_quick_css(&css) {
        Ok(()) => {
            *QUICK_CSS_DRAFT.lock().unwrap_or_else(|e| e.into_inner()) = Some(css);
            settings_model::set("useQuickCss", true);
            QUICK_CSS_REV.store(styles::theme_revision(), Ordering::Relaxed);
            notifications::show_with_kind("Applied QuickCSS from clipboard!", 1);
        }
        Err(e) => notifications::show_with_kind(intern(format!("QuickCSS error: {e}")), 3),
    }
}

fn clear_quick_css(_: &'static str) {
    if styles::set_quick_css("").is_ok() {
        *QUICK_CSS_DRAFT.lock().unwrap_or_else(|e| e.into_inner()) = Some(String::new());
        QUICK_CSS_REV.store(styles::theme_revision(), Ordering::Relaxed);
        notifications::show_with_kind("Cleared QuickCSS.", 1);
    }
}

fn install_preset_click(id: &'static str) {
    match styles::install_preset(id) {
        Ok(file) => notifications::show_with_kind(intern(format!("Installed & enabled {file}!")), 1),
        Err(e) => notifications::show_with_kind(intern(format!("Preset failed: {e}")), 3),
    }
}

fn strip_prefix_token(token: &'static str) -> &'static str {
    token.split_once('\x1f').map_or(token, |(_, rest)| rest)
}

fn toggle_local_theme(token: &'static str, enabled: bool) {
    styles::set_theme_enabled(strip_prefix_token(token), enabled);
}

fn open_theme_file(token: &'static str) {
    let path = styles::themes_dir_path().join(strip_prefix_token(token));
    super::equicord::open(path.as_os_str());
}

fn open_theme_source(token: &'static str) {
    let url = token
        .splitn(3, '\x1f')
        .nth(2)
        .unwrap_or_else(|| strip_prefix_token(token));
    super::equicord::open(OsStr::new(url));
}

fn delete_local_theme(token: &'static str) {
    let file = strip_prefix_token(token);
    let mut armed = ARMED_DELETE.lock().unwrap_or_else(|e| e.into_inner());
    if armed.as_deref() == Some(file) {
        *armed = None;
        drop(armed);
        match styles::delete_theme(file) {
            Ok(()) => notifications::show_with_kind(intern(format!("Deleted theme {file}")), 1),
            Err(e) => notifications::show_with_kind(intern(format!("Delete failed: {e}")), 3),
        }
    } else {
        *armed = Some(file.to_owned());
    }
}

fn paste_local_theme(_: &'static str) {
    let text = Gpui.clipboard_text().or_else(|| {
        natives::call("readClipboard", &serde_json::json!([]))
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
    });
    let Some(css) = text.filter(|s| !s.trim().is_empty()) else {
        notifications::show_with_kind("Clipboard is empty.", 2);
        return;
    };
    let meta = styles::parse_theme_meta("pasted.theme.css", &css);
    let safe: String = meta
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let base = safe.trim_matches('-');
    let name = if base.is_empty() { "pasted" } else { base };
    match styles::write_theme(name, &css) {
        Ok(()) => {
            let file = format!("{name}.theme.css");
            styles::set_theme_enabled(&file, true);
            notifications::show_with_kind(intern(format!("Saved & enabled {file}!")), 1);
        }
        Err(e) => notifications::show_with_kind(intern(format!("Could not save theme: {e}")), 3),
    }
}

fn edit_new_link(_: &'static str, text: &str) {
    *NEW_LINK.lock().unwrap_or_else(|e| e.into_inner()) = text.to_owned();
}

fn add_link_from_input(_: &'static str) {
    let raw = NEW_LINK.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match styles::add_theme_link(&raw) {
        Ok(url) => {
            NEW_LINK.lock().unwrap_or_else(|e| e.into_inner()).clear();
            styles::sync_online_themes_async();
            notifications::show_with_kind(intern(format!("Added online theme: {url}")), 1);
        }
        Err(e) => notifications::show_with_kind(intern(e), 2),
    }
}

fn paste_online_link(_: &'static str) {
    let text = Gpui.clipboard_text().or_else(|| {
        natives::call("readClipboard", &serde_json::json!([]))
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
    });
    let Some(url) = text else {
        notifications::show_with_kind("Clipboard is empty.", 2);
        return;
    };
    match styles::add_theme_link(&url) {
        Ok(clean) => {
            styles::sync_online_themes_async();
            notifications::show_with_kind(intern(format!("Added & syncing {clean}")), 1);
        }
        Err(e) => notifications::show_with_kind(intern(e), 2),
    }
}

fn remove_online_link(token: &'static str) {
    styles::remove_theme_link(strip_prefix_token(token));
    notifications::show_with_kind("Removed online theme link.", 1);
}

fn toggle_plugin_style(token: &'static str, enabled: bool) {
    if let Some((owner, id)) = token.split_once('\x1f') {
        let _ = styles::set_style_enabled(owner, id, enabled);
    }
}

fn format_byte_size(len: usize) -> &'static str {
    if len == 0 {
        "0 B"
    } else if len < 100 {
        "< 100 B"
    } else if len < 1024 {
        match len / 100 {
            1 => "~100 B",
            2 => "~200 B",
            3 => "~300 B",
            4 => "~400 B",
            5 => "~500 B",
            6 => "~600 B",
            7 => "~700 B",
            8 => "~800 B",
            9 => "~900 B",
            _ => "~1 KB",
        }
    } else if len < 1024 * 1024 {
        intern(format!("{} KB", len.div_ceil(1024)))
    } else {
        intern(format!("{:.1} MB", len as f64 / (1024.0 * 1024.0)))
    }
}

fn row(g: &Gpui, gap: f32, justify: u8) -> Div {
    g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, gap);
        style.put(style.layout.align_items, CENTER);
        style.put(style.layout.justify_content, justify);
    })
}

fn swatch_dot(g: &Gpui, color: [f32; 4]) -> Div {
    g.style(g.div(), |style| {
        style.px::<2>(style.layout.size, 14.0);
        style.px::<4>(style.layout.corner_radii, 7.0);
        style.background(color);
        style.border();
    })
}

fn local_theme_card(g: &Gpui, meta: &styles::ThemeMeta, surface: [f32; 4], text: [f32; 4], muted: [f32; 4]) -> Div {
    let toggle_id = intern(format!("th-toggle\x1f{}", meta.file));
    let open_id = intern(format!("th-open\x1f{}", meta.file));
    let del_id = intern(format!("th-del\x1f{}", meta.file));
    let title = if meta.version.is_empty() {
        intern(meta.name.clone())
    } else {
        intern(format!("{} v{}", meta.name, meta.version))
    };
    let byline = intern(format!("by {} • {}", meta.author, meta.file));
    let desc = intern(meta.description.clone());

    let header = row(g, 8.0, SPACE_BETWEEN);
    let header = g.child(header, g.text(title, 16.0, 700.0, text));
    let header = g.child(
        header,
        g.switch_row(toggle_id, "", "", meta.enabled, toggle_local_theme),
    );

    let armed = ARMED_DELETE.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(meta.file.as_str());
    let del_label = if armed { "Confirm Delete" } else { "Delete" };
    let mut actions = row(g, 6.0, START);
    actions = g.child(
        actions,
        g.button_for_with(g.div(), open_id, "Open File", SECONDARY, SMALL, false, open_theme_file),
    );
    if meta.source.starts_with("https://") {
        let src_id = intern(format!("th-src\x1f{}\x1f{}", meta.file, meta.source));
        actions = g.child(
            actions,
            g.button_for_with(g.div(), src_id, "Source", SECONDARY, SMALL, false, open_theme_source),
        );
    }
    actions = g.child(
        actions,
        g.button_for_with(g.div(), del_id, del_label, DANGER, SMALL, false, delete_local_theme),
    );

    let card = g.card(6.0, 12.0, surface, true);
    let card = g.child(card, header);
    let card = g.child(card, g.text(byline, 12.0, 0.0, muted));
    let card = g.child(card, g.text(desc, 13.0, 0.0, muted));
    g.child(card, actions)
}

pub fn render(g: &Gpui) -> Div {
    let (palette, local_metas) = cached_theme_state();
    let surface = DEFAULT_SURFACE;
    let text = DEFAULT_TEXT;
    let muted = DEFAULT_MUTED;

    let enabled_count = local_metas.iter().filter(|m| m.enabled).count();
    let links = styles::theme_links();
    let quick_enabled = settings_model::get("useQuickCss");
    let cur_rev = styles::theme_revision();
    let quick_css = {
        let mut draft = QUICK_CSS_DRAFT.lock().unwrap_or_else(|e| e.into_inner());
        if draft.is_none() || QUICK_CSS_REV.load(Ordering::Relaxed) != cur_rev {
            let fresh = styles::get_quick_css();
            *draft = Some(fresh.clone());
            QUICK_CSS_REV.store(cur_rev, Ordering::Relaxed);
            fresh
        } else {
            draft.clone().unwrap_or_default()
        }
    };

    // 1. Header & Quick Actions
    let mut page = g.stack(16.0);
    page = g.child(
        page,
        g.heading(
            &SharedString::new("Themes & QuickCSS"),
            &SharedString::new(
                "Manage local .theme.css files, online HTTPS theme links, built-in presets, and live QuickCSS variables.",
            ),
        ),
    );

    let summary_line = intern(format!(
        "{enabled_count}/{} local theme(s) active • {} online link(s) • QuickCSS {} • {} active CSS variable(s)",
        local_metas.len(),
        links.len(),
        if quick_enabled { "ON" } else { "OFF" },
        palette.vars.len(),
    ));
    let mut quick_actions = g.style(row(g, 8.0, START), |style| {
        style.put(style.layout.flex_wrap, 1u8);
    });
    quick_actions = g.child(
        quick_actions,
        g.button_for_with(
            g.div(),
            "th-open-dir",
            "Open Themes Folder",
            PRIMARY,
            SMALL,
            false,
            open_themes_folder,
        ),
    );
    quick_actions = g.child(
        quick_actions,
        g.button_for_with(
            g.div(),
            "th-open-qcss",
            "Edit QuickCSS File",
            SECONDARY,
            SMALL,
            false,
            open_quick_css_file,
        ),
    );
    quick_actions = g.child(
        quick_actions,
        g.button_for_with(
            g.div(),
            "th-reload",
            "Reload Themes",
            SECONDARY,
            SMALL,
            false,
            reload_themes,
        ),
    );
    quick_actions = g.child(
        quick_actions,
        g.button_for_with(
            g.div(),
            "th-paste-local",
            "Paste Theme",
            SECONDARY,
            SMALL,
            false,
            paste_local_theme,
        ),
    );
    if !links.is_empty() {
        quick_actions = g.child(
            quick_actions,
            g.button_for_with(
                g.div(),
                "th-sync",
                "Sync Online Themes",
                SECONDARY,
                SMALL,
                false,
                sync_online,
            ),
        );
    }
    if enabled_count > 0 {
        quick_actions = g.child(
            quick_actions,
            g.button_for_with(
                g.div(),
                "th-disable-all",
                "Disable All Themes",
                DANGER,
                SMALL,
                false,
                disable_all,
            ),
        );
    }

    let mut overview_card = g.card(8.0, 14.0, surface, true);
    let mut title_row = row(g, 8.0, START);
    title_row = g.child(title_row, g.text("Active Theme Status", 16.0, 600.0, text));
    for swatch in [palette.surface, palette.accent, palette.text, palette.muted]
        .into_iter()
        .flatten()
    {
        title_row = g.child(title_row, swatch_dot(g, swatch));
    }
    overview_card = g.child(overview_card, title_row);
    overview_card = g.child(overview_card, g.text(summary_line, 14.0, 0.0, muted));
    overview_card = g.child(overview_card, quick_actions);
    page = g.child(page, overview_card);

    // 2. QuickCSS Card
    let mut qcss_card = g.card(8.0, 14.0, surface, true);
    qcss_card = g.child(
        qcss_card,
        g.form_switch(
            "useQuickCss",
            "Enable QuickCSS",
            "Apply custom CSS rules and variables from settings/quickCss.css.",
            quick_enabled,
            false,
            toggle_quick_css,
        ),
    );
    let qcss_holder = || {
        g.style(g.div(), |style| {
            style.width(1.0);
        })
    };
    if let Some(input) = g.text_input(
        qcss_holder,
        "eq-quick-css-input",
        &quick_css,
        ":root { --background-primary: #111218; --brand-500: #5865f2; }",
        edit_quick_css,
    ) {
        qcss_card = g.child(qcss_card, input);
    }
    let mut qcss_btns = row(g, 8.0, START);
    qcss_btns = g.child(
        qcss_btns,
        g.button_for_with(
            g.div(),
            "th-paste-qcss",
            "Paste QuickCSS",
            SECONDARY,
            SMALL,
            false,
            paste_quick_css,
        ),
    );
    qcss_btns = g.child(
        qcss_btns,
        g.button_for_with(
            g.div(),
            "th-clear-qcss",
            "Clear QuickCSS",
            DANGER,
            SMALL,
            quick_css.is_empty(),
            clear_quick_css,
        ),
    );
    qcss_btns = g.child(qcss_btns, g.text(format_byte_size(quick_css.len()), 12.0, 0.0, muted));
    qcss_card = g.child(qcss_card, qcss_btns);
    page = g.child(page, qcss_card);

    // 3. Built-in Theme Presets
    let mut presets_card = g.card(8.0, 14.0, surface, true);
    presets_card = g.child(presets_card, g.text("Built-in Theme Presets", 16.0, 600.0, text));
    presets_card = g.child(
        presets_card,
        g.text(
            "One-click install and enable popular themes directly into your themes folder.",
            14.0,
            0.0,
            muted,
        ),
    );
    let mut preset_row = g.style(row(g, 8.0, START), |style| {
        style.put(style.layout.flex_wrap, 1u8);
    });
    for preset in &styles::PRESETS {
        let file = format!("{}.theme.css", preset.id);
        let active = styles::is_theme_enabled(&file);
        let variant = if active { PRIMARY } else { SECONDARY };
        let label = if active {
            intern(format!("✓ {}", preset.name))
        } else {
            preset.name
        };
        let mut pill = row(g, 4.0, START);
        pill = g.child(pill, swatch_dot(g, preset.swatch));
        pill = g.child(
            pill,
            g.button_for_with(g.div(), preset.id, label, variant, SMALL, false, install_preset_click),
        );
        preset_row = g.child(preset_row, pill);
    }
    presets_card = g.child(presets_card, preset_row);
    page = g.child(page, presets_card);

    // 4. Local Themes Grid
    page = g.child(
        page,
        g.text(
            intern(format!("Local Themes ({})", local_metas.len())),
            16.0,
            600.0,
            text,
        ),
    );
    if local_metas.is_empty() {
        page = g.child(
            page,
            g.text(
                "No local .css themes installed yet. Drop .theme.css files in the Themes folder or pick a preset above.",
                14.0,
                0.0,
                muted,
            ),
        );
    } else {
        for pair in local_metas.chunks(2) {
            let left = local_theme_card(g, &pair[0], surface, text, muted);
            let right = pair
                .get(1)
                .map_or_else(|| g.div(), |m| local_theme_card(g, m, surface, text, muted));
            page = g.child(page, halves(g, left, right));
        }
    }

    // 5. Online Themes (themeLinks)
    let mut online_card = g.card(8.0, 14.0, surface, true);
    online_card = g.child(
        online_card,
        g.text(intern(format!("Online Themes ({})", links.len())), 16.0, 600.0, text),
    );
    online_card = g.child(
        online_card,
        g.text(
            "Add HTTPS URLs to raw .css theme files (one URL at a time). Cached locally for fast startup.",
            14.0,
            0.0,
            muted,
        ),
    );
    let link_draft = NEW_LINK.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut add_row = row(g, 8.0, START);
    let input_holder = || {
        g.style(g.div(), |style| {
            style.flex_grow(1.0);
        })
    };
    if let Some(input) = g.text_input(
        input_holder,
        "eq-theme-link-input",
        &link_draft,
        "https://raw.githubusercontent.com/.../theme.css",
        edit_new_link,
    ) {
        add_row = g.child(add_row, input);
    }
    add_row = g.child(
        add_row,
        g.button_for_with(
            g.div(),
            "th-add-link",
            "Add Link",
            PRIMARY,
            SMALL,
            link_draft.trim().is_empty(),
            add_link_from_input,
        ),
    );
    add_row = g.child(
        add_row,
        g.button_for_with(
            g.div(),
            "th-paste-link",
            "Paste URL",
            SECONDARY,
            SMALL,
            false,
            paste_online_link,
        ),
    );
    online_card = g.child(online_card, add_row);

    for url in &links {
        let status = match styles::cached_online_theme_mem_len(url) {
            Some(len) => format!("Cached ({len} B)"),
            None => "Pending sync".to_owned(),
        };
        let rm_id = intern(format!("th-rm-link\x1f{url}"));
        let mut entry = row(g, 8.0, SPACE_BETWEEN);
        entry = g.child(entry, g.text(intern(format!("{url} — {status}")), 12.0, 0.0, muted));
        entry = g.child(
            entry,
            g.button_for_with(g.div(), rm_id, "Remove", DANGER, SMALL, false, remove_online_link),
        );
        online_card = g.child(online_card, entry);
    }
    page = g.child(page, online_card);

    // 6. Plugin Stylesheets
    let plugin_styles_val = styles::list_styles();
    let plugin_styles = plugin_styles_val.as_array().map(Vec::as_slice).unwrap_or(&[]);
    if !plugin_styles.is_empty() {
        let mut ps_card = g.card(8.0, 14.0, surface, true);
        ps_card = g.child(
            ps_card,
            g.text(
                intern(format!("Plugin Stylesheets ({})", plugin_styles.len())),
                16.0,
                600.0,
                text,
            ),
        );
        for st in plugin_styles.iter().take(12) {
            let owner = st["owner"].as_str().unwrap_or("Plugin");
            let id = st["id"].as_str().unwrap_or("style");
            let enabled = st["enabled"].as_bool().unwrap_or(true);
            let len = st["css"].as_str().map_or(0, str::len);
            let token = intern(format!("{owner}\x1f{id}"));
            let title = intern(format!("{owner} - {id}"));
            let desc = format_byte_size(len);
            ps_card = g.child(
                ps_card,
                g.form_switch(token, title, desc, enabled, false, toggle_plugin_style),
            );
        }
        page = g.child(page, ps_card);
    }

    g.center(page)
}
