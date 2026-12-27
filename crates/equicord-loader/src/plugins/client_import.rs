use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};

use crate::api::settings_model::{self, Literal};
use crate::api::styles;
use crate::home;

const LIMIT: u64 = 8 << 20;

struct Candidate {
    id: &'static str,
    name: &'static str,
    dir: PathBuf,
    themes_only: bool,
}

fn candidates() -> Vec<Candidate> {
    let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let data = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        user.as_ref().map(|user| user.join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| user.as_ref().map(|user| user.join(".config")))
    };
    let (Some(data), Some(user)) = (data, user) else {
        return Vec::new();
    };
    let flatpak = user.join(".var/app");
    let own = home();
    [
        ("deadbolt", "Deadbolt (desktop)", data.join("Deadbolt")),
        ("equicord", "Equicord", data.join("Equicord")),
        ("vencord", "Vencord", data.join("Vencord")),
        ("equibop", "Equibop", data.join("equibop")),
        ("vesktop", "Vesktop", data.join("vesktop")),
        (
            "vencorddesktop",
            "Vesktop (old Vencord Desktop)",
            data.join("VencordDesktop"),
        ),
        (
            "equibop-flatpak",
            "Equibop (Flatpak)",
            flatpak.join("io.github.equicord.equibop/config/equibop"),
        ),
        (
            "vesktop-flatpak",
            "Vesktop (Flatpak)",
            flatpak.join("dev.vencord.Vesktop/config/vesktop"),
        ),
        ("betterdiscord", "BetterDiscord", data.join("BetterDiscord")),
    ]
    .into_iter()
    .filter(|(_, _, dir)| *dir != own)
    .map(|(id, name, dir)| Candidate {
        id,
        name,
        dir,
        themes_only: id == "betterdiscord",
    })
    .collect()
}

fn read_text(path: &Path) -> Option<String> {
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= LIMIT).then_some(text)
}

fn settings_of(source: &Candidate) -> Option<Value> {
    if source.themes_only {
        return None;
    }
    serde_json::from_str(&read_text(&source.dir.join("settings/settings.json"))?).ok()
}

fn quick_css_of(source: &Candidate) -> String {
    if source.themes_only {
        return String::new();
    }
    read_text(&source.dir.join("settings/quickCss.css")).unwrap_or_default()
}

fn theme_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir.join("themes"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.to_ascii_lowercase().ends_with(".css"))
        .collect()
}

fn enabled(config: &Value) -> bool {
    config["enabled"] == true
}

pub(super) fn sources(_: &Value) -> Result<Value, String> {
    let mut found: Vec<(u64, Value)> = Vec::new();
    for source in candidates() {
        if !source.dir.is_dir() {
            continue;
        }
        let settings = settings_of(&source).unwrap_or_default();
        let quick_css = !quick_css_of(&source).trim().is_empty();
        let themes = theme_files(&source.dir).len();
        let plugins = settings["plugins"]
            .as_object()
            .map_or(0, |all| all.values().filter(|config| enabled(config)).count());
        let links = settings["themeLinks"].as_array().map_or(0, Vec::len);
        if plugins == 0 && themes == 0 && links == 0 && !quick_css {
            continue;
        }
        let last_used = ["settings/settings.json", "settings/quickCss.css", "themes"]
            .iter()
            .filter_map(|file| fs::metadata(source.dir.join(file)).ok()?.modified().ok())
            .filter_map(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|time| time.as_millis() as u64)
            .max()
            .unwrap_or(0);
        found.push((
            last_used,
            json!({
                "id": source.id,
                "name": source.name,
                "dir": source.dir.to_string_lossy(),
                "themesOnly": source.themes_only,
                "enabledPlugins": plugins,
                "themeFiles": themes,
                "themeLinks": links,
                "quickCss": quick_css,
                "lastUsed": last_used,
            }),
        ));
    }
    found.sort_by_key(|(last_used, _)| std::cmp::Reverse(*last_used));
    Ok(found.into_iter().map(|(_, source)| source).collect())
}

fn union(key: &str, add: &Value) -> usize {
    let mut list = settings_model::value(key)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let before = list.len();
    for item in add.as_array().into_iter().flatten() {
        if item.is_string() && !list.contains(item) {
            list.push(item.clone());
        }
    }
    let added = list.len() - before;
    if added > 0 {
        settings_model::put(key, Value::Array(list));
    }
    added
}

pub(super) fn run(args: &Value) -> Result<Value, String> {
    let source = candidates()
        .into_iter()
        .find(|source| args[0].as_str() == Some(source.id))
        .ok_or("Unknown import source.")?;
    let options = &args[1];
    settings_model::known().map_err(str::to_owned)?;
    let settings = settings_of(&source);
    let broken = || format!("{}'s settings file looks broken, so nothing was imported.", source.name);
    if settings.is_none() && !source.themes_only && source.dir.join("settings/settings.json").exists() {
        return Err(broken());
    }
    let settings = settings.unwrap_or_default();

    let (mut count, mut on, mut missing) = (0, 0, Vec::new());
    if options["plugins"] == true {
        let known: BTreeSet<&str> = crate::plugins::all().iter().map(|plugin| plugin.name).collect();
        let mut keys = Vec::new();
        for (name, config) in settings["plugins"].as_object().into_iter().flatten() {
            let Some(config) = config.as_object() else {
                continue;
            };
            let is_on = config.get("enabled") == Some(&Value::Bool(true));
            if !known.contains(name.as_str()) {
                if is_on {
                    missing.push(name.clone());
                }
                continue;
            }
            count += 1;
            on += usize::from(is_on);
            keys.extend(
                config
                    .keys()
                    .filter(|key| !key.contains('.'))
                    .map(|key| (format!("plugins.{name}.{key}"), Literal::Custom("null"))),
            );
        }
        settings_model::import(&settings, keys).map_err(|_| broken())?;
    }

    let (mut copied, mut skipped, mut links) = (0, 0, 0);
    if options["themes"] == true {
        let target = styles::themes_dir_path();
        fs::create_dir_all(&target).map_err(|_| "Could not create the themes folder.")?;
        for name in theme_files(&source.dir) {
            let Some(css) = read_text(&source.dir.join("themes").join(&name)) else {
                skipped += 1;
                continue;
            };
            match fs::File::create_new(target.join(&name)) {
                Ok(mut file) => {
                    std::io::Write::write_all(&mut file, css.as_bytes())
                        .map_err(|_| format!("Could not copy the theme {name}."))?;
                    copied += 1;
                }
                Err(_) => skipped += 1,
            }
        }
        links = union("themeLinks", &settings["themeLinks"]);
        if settings_model::get_or("enableOnlineThemes", true) {
            let enabled_links = match settings["enabledThemeLinks"].is_array() {
                true => &settings["enabledThemeLinks"],
                false => &settings["themeLinks"],
            };
            union("enabledThemeLinks", enabled_links);
        }
        union("enabledThemes", &settings["enabledThemes"]);
        styles::reload_themes();
    }

    let (mut quick_css, mut backup) = (false, false);
    let css = quick_css_of(&source);
    if options["quickCss"] == true && !css.trim().is_empty() {
        let current = styles::get_quick_css();
        if !current.trim().is_empty() && current.trim() != css.trim() {
            let stamp = jiff::Timestamp::now().to_string().replace([':', '.'], "-");
            let folder = home().join("settings");
            fs::create_dir_all(&folder)
                .and_then(|()| fs::write(folder.join(format!("quickCss.before-import-{stamp}.css")), &current))
                .map_err(|_| "Could not back up your QuickCSS, so it was not replaced.")?;
            backup = true;
        }
        styles::set_quick_css(&css)?;
        settings_model::set("useQuickCss", true);
        quick_css = true;
    }

    Ok(json!({
        "plugins": count,
        "enabled": on,
        "missing": missing,
        "themesCopied": copied,
        "themesSkipped": skipped,
        "themeLinks": links,
        "quickCss": quick_css,
        "backup": backup,
    }))
}
