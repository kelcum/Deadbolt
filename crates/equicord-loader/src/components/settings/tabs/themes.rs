use std::ffi::OsStr;
use std::sync::Mutex;

use serde_json::Value;

use super::equicord::open;
use super::plugins::{halves, row};
use super::{LINK, MUTED, RED, SURFACE, TEXT, YELLOW};
use crate::api::settings_model::{self, ONLINE_THEMES};
use crate::components::artwork;
use crate::components::gpui::{intern, Access, Align, Choice, Div, Gpui, Size, Variant};
use crate::log;
use crate::patches::themes::{self, Listed, Source};
use crate::utils::sync::lock;

const SHOW_ALL: &str = "show-all";
const SHOW_ONLINE: &str = "show-online";
const SHOW_LOCAL: &str = "show-local";
const SHOW_ENABLED: &str = "show-enabled";
const SHOW_DISABLED: &str = "show-disabled";
const PLACEHOLDER: &str = "https://example.com/theme.css";

const FILTERS: [Choice; 5] = [
    Choice {
        label: "Show All",
        value: SHOW_ALL,
        icon: None,
    },
    Choice {
        label: "Online Themes",
        value: SHOW_ONLINE,
        icon: None,
    },
    Choice {
        label: "Local Themes",
        value: SHOW_LOCAL,
        icon: None,
    },
    Choice {
        label: "Enabled",
        value: SHOW_ENABLED,
        icon: None,
    },
    Choice {
        label: "Disabled",
        value: SHOW_DISABLED,
        icon: None,
    },
];

static SEARCH: Mutex<String> = Mutex::new(String::new());
static FILTER: Mutex<&'static str> = Mutex::new(SHOW_ALL);
static THEME_LINK: Mutex<String> = Mutex::new(String::new());
static ADDING: Mutex<Adding> = Mutex::new(Adding::Idle);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Adding {
    Idle,
    Checking,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Online,
    Local,
    Enabled,
    Disabled,
}

impl Filter {
    fn named(value: &str) -> Self {
        match value {
            SHOW_ONLINE => Self::Online,
            SHOW_LOCAL => Self::Local,
            SHOW_ENABLED => Self::Enabled,
            SHOW_DISABLED => Self::Disabled,
            _ => Self::All,
        }
    }
}

fn shown(theme: &Listed, enabled: bool, search: &str, filter: Filter) -> bool {
    let kept = match filter {
        Filter::All => true,
        Filter::Online => theme.source == Source::Online,
        Filter::Local => theme.source == Source::Local,
        Filter::Enabled => enabled,
        Filter::Disabled => !enabled,
    };
    kept && (search.trim().is_empty() || theme.name.to_lowercase().contains(&search.to_lowercase()))
}

fn open_folder() {
    let folder = themes::folder();
    match std::fs::create_dir_all(&folder) {
        Ok(()) => open(folder.as_os_str()),
        Err(error) => log(&format!("themes: the themes folder could not be made: {error}")),
    }
}

fn edit_quick_css() {
    let path = themes::quick_css();
    let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map(drop)
    });
    match made {
        Ok(()) => open(path.as_os_str()),
        Err(error) => log(&format!("themes: quickCss.css could not be made: {error}")),
    }
}

fn link(url: &'static str) {
    open(OsStr::new(url));
}

fn add() {
    let theme_link = lock(&THEME_LINK).trim().to_owned();
    let mut adding = lock(&ADDING);
    if theme_link.is_empty() || *adding == Adding::Checking {
        return;
    }
    *adding = Adding::Checking;
    drop(adding);
    themes::add_link(theme_link, |result| {
        *lock(&ADDING) = match result {
            Ok(()) => {
                lock(&THEME_LINK).clear();
                Adding::Idle
            }
            Err(why) => Adding::Failed(why),
        };
    });
}

fn remove(arg: &'static str) {
    if let Some(theme_link) = arg.strip_prefix("remove ") {
        themes::remove_link(theme_link);
    }
}

fn card(g: &Gpui, theme: &Listed, enabled: bool, online: bool) -> Div {
    let id = intern(theme.file.clone());
    let mut controls = row(g, 0.0, Align::Start);
    let switch = match theme.source {
        Source::Local => g.switch_row(id, "", "", enabled, themes::set_enabled),
        Source::Online => {
            controls = g.icon_button(
                controls,
                intern(format!("remove {}", theme.file)),
                "icons/Trash.svg",
                "Delete",
                false,
                remove,
            );
            let access = if online { Access::Enabled } else { Access::Disabled };
            g.switch_with(id, "", "", enabled, access, themes::set_link_enabled)
        }
    };
    let controls = g.child(controls, switch);
    let author = if theme.author.is_empty() {
        "Unknown"
    } else {
        &theme.author
    };
    let title = g.child(g.stack(2.0), g.text(intern(theme.name.clone()), 16.0, 700.0, TEXT));
    let title = g.child(title, g.text(intern(format!("by {author}")), 13.0, 0.0, MUTED));
    let header = g.child(g.child(row(g, 8.0, Align::SpaceBetween), title), controls);
    let description = if theme.description.is_empty() {
        &theme.summary
    } else {
        &theme.description
    };
    let note = g.style(g.text(intern(description.clone()), 13.0, 0.0, MUTED), |style| {
        style.px::<1>(style.layout.line_height, 16.25);
        style.px::<1>(style.layout.size + 8, 34.0);
        style.put(style.layout.overflow, [2u8; 2]); // Hidden in both axes.
    });
    let icon = match theme.source {
        Source::Local => artwork::FOLDER,
        Source::Online => "icons/GlobeEarth.svg",
    };
    let footer = g.style(row(g, 6.0, Align::Start), |style| {
        style.px::<1>(style.layout.size + 8, 18.0)
    });
    let mut footer = g.child(footer, g.hover_icon(icon, 16.0, MUTED, MUTED));
    let mut parts = Vec::new();
    if (theme.website.starts_with("https://") || theme.website.starts_with("http://"))
        && !theme.website.contains(char::is_control)
    {
        parts.push(("Website", Some(intern(theme.website.clone()))));
    }
    let invite = theme.invite.rsplit('/').next().unwrap_or_default();
    if !invite.is_empty() && invite.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        if !parts.is_empty() {
            parts.push(("\u{2022}", None));
        }
        parts.push(("Discord Server", Some(intern(format!("https://discord.gg/{invite}")))));
    }
    if !parts.is_empty() {
        footer = g.child(footer, g.rich_text(&parts, 13.0, LINK, link));
    }
    g.child(g.child(g.child(g.card(6.0, 12.0, SURFACE, true), header), note), footer)
}

fn grid(g: &Gpui, mut page: Div, listed: &[Listed], on: impl Fn(&Listed) -> bool, online: bool) -> Div {
    if themes::status() == themes::Status::Starting {
        return g.child(page, g.text("Loading themes...", 14.0, 0.0, MUTED));
    }
    let search = lock(&SEARCH).clone();
    let filter = Filter::named(*lock(&FILTER));
    let cards: Vec<Div> = listed
        .iter()
        .filter(|theme| shown(theme, on(theme), &search, filter))
        .map(|theme| card(g, theme, on(theme), online))
        .collect();
    if cards.is_empty() {
        let empty = if listed.is_empty() {
            "No themes installed yet. Add theme files to your themes folder or add an online theme above to get started."
        } else {
            "No themes match your search or filter criteria."
        };
        return g.child(page, g.text(empty, 14.0, 0.0, MUTED));
    }
    let mut cards = cards.into_iter();
    while let Some(left) = cards.next() {
        let right = cards.next().unwrap_or_else(|| g.div());
        page = g.child(page, halves(g, left, right));
    }
    page
}

pub fn render(g: &Gpui) -> Div {
    let listed = themes::listed();
    let enabled = themes::enabled();
    let enabled_links = themes::enabled_links();
    let online = ONLINE_THEMES.get();
    let on = |theme: &Listed| match theme.source {
        Source::Local => enabled.contains(&theme.file),
        Source::Online => enabled_links.contains(&theme.file),
    };
    let mut page = g.stack(16.0);
    let status = themes::status();
    let warning = match status {
        themes::Status::Off(_) => Some(RED),
        themes::Status::Waiting { .. } => Some(YELLOW),
        themes::Status::Starting | themes::Status::Original | themes::Status::Applied { .. } => None,
    };
    if let Some(color) = warning {
        let text = g.rich_text(&[(intern(status.describe()), None)], 14.0, TEXT, link);
        page = g.child(page, g.notice("icons/Warning.svg", color, text));
    }
    page = g.child(
        page,
        g.text_block(
            "Theme Management",
            "Customize Discord's appearance with themes. Add local .css files or load themes directly from URLs.",
        ),
    );
    page = g.child(
        page,
        g.text_block(
            "Quick Actions",
            "Shortcuts for managing your themes. Open your themes folder to add new themes, use QuickCSS for quick style tweaks, or reload themes after making changes.",
        ),
    );
    let actions = g.action_row(
        true,
        None,
        &[
            (
                "\u{2003}\u{2002}Open Themes Folder",
                artwork::FOLDER,
                124.0,
                open_folder,
            ),
            (
                "\u{2003}\u{2002}Load missing Themes",
                artwork::RESTART,
                126.0,
                themes::reload,
            ),
            (
                "\u{2003}\u{2002}Edit QuickCSS",
                artwork::PAINTBRUSH,
                88.0,
                edit_quick_css,
            ),
        ],
    );
    page = g.child(page, g.child(g.card(0.0, 3.0, SURFACE, true), actions));
    page = g.child(page, g.divider());
    page = g.child(
        page,
        g.text_block(
            "Online Themes",
            "Load themes directly from URLs instead of local files. Online themes auto-update when the source changes, so you always have the latest version without manual downloads.",
        ),
    );
    page = g.child(
        page,
        g.switch_row(
            ONLINE_THEMES.key,
            ONLINE_THEMES.label,
            "Toggle online theme loading. When disabled, all online themes will be turned off and you won't be able to add new ones.",
            online,
            |key, on| {
                settings_model::set(key, on);
                if !on {
                    settings_model::put(themes::ENABLED_LINKS_KEY, Value::Array(Vec::new()));
                }
            },
        ),
    );
    page = g.child(page, g.divider());
    let about = g.rich_text(
        &[
            ("Looking for themes? Search on", None),
            ("GitHub.", Some("https://github.com/search?q=discord+theme")),
        ],
        14.0,
        LINK,
        link,
    );
    page = g.child(page, g.notice("icons/CircleInformation.svg", LINK, about));
    let grow = || {
        g.style(g.div(), |style| {
            style.grow();
            if !online {
                style.opacity(0.5);
            }
        })
    };
    let typed = lock(&THEME_LINK).clone();
    let mut line = row(g, 8.0, Align::Start);
    if let Some(input) = g.text_input(grow, "theme-link", &typed, PLACEHOLDER, |_, text| {
        *lock(&THEME_LINK) = text.to_owned();
        let mut adding = lock(&ADDING);
        if *adding != Adding::Checking {
            *adding = Adding::Idle;
        }
    }) {
        line = g.child(line, input);
    }
    let adding = lock(&ADDING).clone();
    let disabled = !online || adding == Adding::Checking || lock(&THEME_LINK).trim().is_empty();
    line = g.button_with(line, "Add", Variant::Primary, Size::Md, false, None, disabled, add);
    page = g.child(page, line);
    match adding {
        Adding::Idle => {}
        Adding::Checking => page = g.child(page, g.text("Checking...", 14.0, 0.0, MUTED)),
        Adding::Failed(why) => page = g.child(page, g.text(intern(format!("Error: {why}")), 14.0, 0.0, RED)),
    }
    page = g.child(page, g.divider());
    page = g.child(
        page,
        g.text_block(
            "Installed Themes",
            "Manage your themes here. Local themes load from your themes folder, online themes from URLs.",
        ),
    );
    let total = listed.len();
    let local = listed.iter().filter(|theme| theme.source == Source::Local).count();
    let count = format!(
        "{total} theme{} installed ({local} local, {} online) \u{b7} {} enabled",
        if total == 1 { "" } else { "s" },
        total - local,
        listed.iter().filter(|theme| on(theme)).count()
    );
    page = g.child(page, g.text(intern(count), 14.0, 0.0, MUTED));
    let search = lock(&SEARCH).clone();
    let mut filters = row(g, 8.0, Align::Start);
    if let Some(input) = g.text_input(
        || g.style(g.div(), |style| style.grow()),
        "theme-search",
        &search,
        "Search for a theme...",
        |_, text| {
            *lock(&SEARCH) = text.to_owned();
        },
    ) {
        filters = g.child(filters, input);
    }
    let select = g.select("theme-filter", &FILTERS, *lock(&FILTER), false, |filter| {
        *lock(&FILTER) = filter;
    });
    let select = g.child(
        g.style(g.div(), |style| {
            style.px::<1>(style.layout.size, 150.0);
            style.put(style.layout.flex_shrink, 1u64);
        }),
        g.style(select, |style| style.width(1.0)),
    );
    page = g.child(page, g.child(filters, select));
    g.center(grid(g, page, &listed, on, online))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(source: Source) -> Listed {
        Listed {
            file: "rose.css".to_owned(),
            name: "Rose Petal".to_owned(),
            author: "thororen".to_owned(),
            description: "Dark with pink accents.".to_owned(),
            website: String::new(),
            invite: String::new(),
            summary: "3 colors applied, 0 names are not Phoenix tokens, 0 rules ignored.".to_owned(),
            source,
        }
    }

    #[test]
    fn search_matches_the_theme_name_only() {
        for search in ["", " ", "rose", "PETAL", "e p"] {
            assert!(shown(&theme(Source::Local), true, search, Filter::All), "{search}");
        }
        for search in ["thororen", "pink", "rose.css", "petal rose"] {
            assert!(!shown(&theme(Source::Local), true, search, Filter::All), "{search}");
        }
    }

    #[test]
    fn the_filter_follows_the_switch_and_where_the_theme_comes_from() {
        assert!(shown(&theme(Source::Local), true, "", Filter::Enabled));
        assert!(!shown(&theme(Source::Local), false, "", Filter::Enabled));
        assert!(shown(&theme(Source::Local), false, "", Filter::Disabled));
        assert!(!shown(&theme(Source::Local), true, "", Filter::Disabled));
        assert!(shown(&theme(Source::Online), true, "", Filter::Online));
        assert!(!shown(&theme(Source::Local), true, "", Filter::Online));
        assert!(shown(&theme(Source::Local), true, "", Filter::Local));
        assert!(!shown(&theme(Source::Online), true, "", Filter::Local));
        assert_eq!(
            FILTERS.map(|choice| Filter::named(choice.value)),
            [
                Filter::All,
                Filter::Online,
                Filter::Local,
                Filter::Enabled,
                Filter::Disabled
            ]
        );
    }
}
