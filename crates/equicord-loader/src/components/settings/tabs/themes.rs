use std::sync::Mutex;

use super::equicord::open;
use super::plugins::{halves, row};
use super::{MUTED, SURFACE, TEXT};
use crate::api::settings_model::{self, QUICK_CSS};
use crate::components::artwork;
use crate::components::gpui::{intern, Align, Choice, Div, Gpui};
use crate::log;
use crate::patches::themes::{self, Listed};
use crate::utils::sync::lock;

const SHOW_ALL: &str = "show-all";
const SHOW_ENABLED: &str = "show-enabled";
const SHOW_DISABLED: &str = "show-disabled";

const STATUSES: [Choice; 3] = [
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
];

static SEARCH: Mutex<String> = Mutex::new(String::new());
static STATUS: Mutex<&'static str> = Mutex::new(SHOW_ALL);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    All,
    Enabled,
    Disabled,
}

impl Status {
    fn named(value: &str) -> Self {
        match value {
            SHOW_ENABLED => Self::Enabled,
            SHOW_DISABLED => Self::Disabled,
            _ => Self::All,
        }
    }
}

fn shown(theme: &Listed, enabled: bool, search: &str, status: Status) -> bool {
    let state = match status {
        Status::All => true,
        Status::Enabled => enabled,
        Status::Disabled => !enabled,
    };
    let search = search.trim().to_lowercase();
    state
        && (search.is_empty()
            || [&theme.name, &theme.author, &theme.description, &theme.file]
                .iter()
                .any(|text| text.to_lowercase().contains(&search)))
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

fn card(g: &Gpui, theme: &Listed, enabled: bool) -> Div {
    let switch = g.switch_row(intern(theme.file.clone()), "", "", enabled, themes::set_enabled);
    let header = g.style(row(g, 8.0, Align::SpaceBetween), |style| {
        style.px::<1>(style.layout.size + 8, 24.0)
    });
    let header = g.child(
        g.child(header, g.text(intern(theme.name.clone()), 16.0, 700.0, TEXT)),
        switch,
    );
    let mut card = g.child(g.card(6.0, 12.0, SURFACE, true), header);
    if !theme.author.is_empty() {
        card = g.child(card, g.text(intern(format!("by {}", theme.author)), 13.0, 600.0, MUTED));
    }
    if !theme.description.is_empty() {
        card = g.child(card, g.text(intern(theme.description.clone()), 13.0, 0.0, MUTED));
    }
    g.child(card, g.text(intern(theme.summary.clone()), 12.0, 0.0, MUTED))
}

fn empty_text(status: &themes::Status) -> String {
    match status {
        themes::Status::Off(_) => status.describe(),
        themes::Status::Starting
        | themes::Status::Original
        | themes::Status::Applied { .. }
        | themes::Status::Waiting { .. } => {
            "No themes yet. Put a .css theme file in the themes folder and it shows up here.".to_owned()
        }
    }
}

fn grid(g: &Gpui, mut page: Div, listed: &[Listed], enabled: &[String]) -> Div {
    if listed.is_empty() {
        return g.child(page, g.text(intern(empty_text(&themes::status())), 14.0, 0.0, MUTED));
    }
    let search = lock(&SEARCH).clone();
    let status = Status::named(*lock(&STATUS));
    let on = |theme: &Listed| enabled.contains(&theme.file);
    let cards: Vec<Div> = listed
        .iter()
        .filter(|theme| shown(theme, on(theme), &search, status))
        .map(|theme| card(g, theme, on(theme)))
        .collect();
    if cards.is_empty() {
        return g.child(page, g.text("No themes meet the search criteria.", 14.0, 0.0, MUTED));
    }
    let mut cards = cards.into_iter();
    while let Some(left) = cards.next() {
        let right = cards.next().unwrap_or_else(|| g.div());
        page = g.child(page, halves(g, left, right));
    }
    page
}

pub fn render(g: &Gpui) -> Div {
    let (listed, quick) = themes::listed();
    let enabled = themes::enabled();
    let page = g.child(
        g.stack(16.0),
        g.text_block(
            "Themes",
            "Themes recolor Discord. Each one is a .css file in the themes folder, and Equicord applies the colors it sets for Discord's own color tokens.",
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
            ("\u{2003}\u{2002}Reload Themes", artwork::RESTART, 92.0, themes::reload),
            ("\u{2003}\u{2002}Edit Quick CSS", artwork::FOLDER, 96.0, edit_quick_css),
        ],
    );
    let page = g.child(page, g.child(g.card(0.0, 3.0, SURFACE, true), actions));
    let notice = g.child(
        g.card(4.0, 16.0, SURFACE, true),
        g.text(intern(themes::status().describe()), 14.0, 0.0, TEXT),
    );
    let page = g.child(page, notice);
    let mut quick_card = g.child(
        g.card(4.0, 16.0, SURFACE, true),
        g.switch_row(
            QUICK_CSS.key,
            QUICK_CSS.label,
            "Apply quickCss.css in the settings folder after every theme.",
            QUICK_CSS.get(),
            settings_model::set,
        ),
    );
    if let Some(quick) = quick {
        quick_card = g.child(quick_card, g.text(intern(quick.summary), 12.0, 0.0, MUTED));
    }
    let page = g.child(page, quick_card);
    let mut filters = g.child(g.stack(8.0), g.text("Filters", 16.0, 700.0, TEXT));
    let search = lock(&SEARCH).clone();
    if let Some(input) = g.text_input(
        || g.div(),
        "theme-search",
        &search,
        "Search for a theme...",
        |_, text| {
            *lock(&SEARCH) = text.to_owned();
        },
    ) {
        filters = g.child(filters, input);
    }
    let status = *lock(&STATUS);
    let select = g.select("theme-status", &STATUSES, status, false, |status| {
        *lock(&STATUS) = status;
    });
    let page = g.child(page, g.child(filters, halves(g, select, g.div())));
    let page = g.child(page, g.text("Local Themes", 16.0, 700.0, TEXT));
    g.center(grid(g, page, &listed, &enabled))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Listed {
        Listed {
            file: "rose.css".to_owned(),
            name: "Rose Petal".to_owned(),
            author: "prism".to_owned(),
            description: "Dark with pink accents.".to_owned(),
            summary: "3 colors applied, 0 names are not Phoenix tokens, 0 rules ignored.".to_owned(),
        }
    }

    #[test]
    fn search_matches_name_author_description_and_file() {
        for search in ["", "rose", "PETAL", " prism ", "pink", "rose.css"] {
            assert!(shown(&theme(), true, search, Status::All), "{search}");
        }
        for search in ["nobody", "petal rose", "colors applied"] {
            assert!(!shown(&theme(), true, search, Status::All), "{search}");
        }
    }

    #[test]
    fn an_engine_that_is_off_says_why_instead_of_asking_for_theme_files() {
        assert_eq!(empty_text(&themes::Status::Off("x.".to_owned())), "Themes are off: x.");
        assert_eq!(
            empty_text(&themes::Status::Original),
            "No themes yet. Put a .css theme file in the themes folder and it shows up here."
        );
    }

    #[test]
    fn the_status_filter_follows_the_switch() {
        assert!(shown(&theme(), true, "", Status::Enabled));
        assert!(!shown(&theme(), false, "", Status::Enabled));
        assert!(shown(&theme(), false, "", Status::Disabled));
        assert!(!shown(&theme(), true, "", Status::Disabled));
        assert_eq!(
            STATUSES.map(|choice| Status::named(choice.value)),
            [Status::All, Status::Enabled, Status::Disabled]
        );
    }
}
