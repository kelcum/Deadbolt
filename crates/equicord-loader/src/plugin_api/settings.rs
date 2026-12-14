use std::collections::{BTreeSet, HashSet};

use serde_json::{Value, json};

use crate::api::settings_model::{self, CLOUD_KEYS, CORE_KEYS, Literal, TEXT_LIMIT, TOGGLES};
use crate::plugins;

pub const CHANGE_EVENT: &str = "equicord:setting";

fn core_keys() -> impl Iterator<Item = (&'static str, Literal)> {
    TOGGLES
        .iter()
        .map(|toggle| (toggle.key, Literal::Bool(toggle.default)))
        .chain(CORE_KEYS)
        .chain(CLOUD_KEYS)
}

const UI_ELEMENTS: [&str; 2] = ["chatBarButtons", "messagePopoverButtons"];

// The declared plugin settings, every other `plugins.<name>.<key>` of the import, or of the store, so both carry what
// this build does not declare, and the `uiElements` switches.
pub fn plugin_keys(import: Option<&Value>) -> Vec<(String, Literal)> {
    let mut keys = plugins::setting_keys();
    let found: Vec<String> = match import {
        Some(json) => json.get("settings").unwrap_or(json)["plugins"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| !name.contains('.'))
            .flat_map(|(name, settings)| {
                settings
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(key, _)| !key.contains('.'))
                    .map(move |(key, _)| format!("plugins.{name}.{key}"))
            })
            .collect(),
        None => settings_model::with_read(|values| {
            values
                .keys()
                .filter(|key| key.starts_with("plugins.") && key.matches('.').count() == 2)
                .cloned()
                .collect()
        }),
    };
    let switches: Vec<String> = match import {
        Some(json) => {
            let elements = &json.get("settings").unwrap_or(json)["uiElements"];
            UI_ELEMENTS
                .iter()
                .flat_map(|kind| {
                    elements[*kind]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(name, _)| !name.contains('.'))
                        .map(move |(name, _)| format!("uiElements.{kind}.{name}.enabled"))
                })
                .collect()
        }
        None => settings_model::with_read(|values| {
            values
                .keys()
                .filter(|key| {
                    UI_ELEMENTS
                        .iter()
                        .any(|kind| key.starts_with(&format!("uiElements.{kind}.")))
                })
                .cloned()
                .collect()
        }),
    };
    keys.extend(switches.into_iter().map(|key| (key, Literal::Bool(true))));
    let known: HashSet<String> = keys.iter().map(|(key, _)| key.clone()).collect();
    keys.extend(
        found
            .into_iter()
            .filter(|key| !known.contains(key))
            .map(|key| (key, Literal::Custom("null"))),
    );
    keys
}

fn stored_children(path: &str) -> BTreeSet<String> {
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("{path}.")
    };
    settings_model::with_read(|values| {
        values
            .keys()
            .filter_map(|key| key.strip_prefix(&prefix)?.split('.').next())
            .map(str::to_owned)
            .collect()
    })
}

fn children(path: &str) -> BTreeSet<String> {
    let mut children = stored_children(path);
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("{path}.")
    };
    children.extend(
        core_keys()
            .filter_map(|(key, _)| key.strip_prefix(&prefix)?.split('.').next())
            .map(str::to_owned),
    );
    if path.is_empty() {
        children.extend(["plugins".to_owned(), "uiElements".to_owned()]);
    } else if path == "uiElements" {
        children.extend(UI_ELEMENTS.map(str::to_owned));
    } else if path == "plugins" {
        children.extend(plugins::all().iter().map(|plugin| plugin.name.to_owned()));
    } else if let Some(name) = path.strip_prefix("plugins.")
        && let Some(plugin) = plugins::all().into_iter().find(|plugin| plugin.name == name)
    {
        children.insert("enabled".to_owned());
        children.extend(
            plugin
                .settings
                .iter()
                .filter(|setting| !matches!(setting.default, Literal::Component))
                .filter_map(|setting| setting.key.strip_prefix(&prefix))
                .map(str::to_owned),
        );
    }
    children
}

fn get(path: &str) -> Value {
    if let Some(value) = settings_model::value(path) {
        return json!({ "value": value });
    }
    if let Some((_, default)) = core_keys().find(|(key, _)| *key == path) {
        return json!({ "value": default.value() });
    }
    if let Some((name, key)) = path.strip_prefix("plugins.").and_then(|rest| rest.split_once('.'))
        && let Some(plugin) = plugins::all().into_iter().find(|plugin| plugin.name == name)
    {
        if key == "enabled" {
            return json!({ "value": plugin.enabled() });
        }
        if let Some(setting) = plugin.settings.iter().find(|setting| setting.key == path) {
            return json!({ "value": setting.default.value() });
        }
    }
    let empty_node = path
        .strip_prefix("uiElements.")
        .is_some_and(|kind| UI_ELEMENTS.contains(&kind));
    json!({ "node": empty_node || !children(path).is_empty() })
}

fn delete(path: &str, quiet: bool) {
    let under = format!("{path}.");
    let keys: Vec<String> = settings_model::with_read(|values| {
        values
            .keys()
            .filter(|key| *key == path || key.starts_with(&under))
            .cloned()
            .collect()
    });
    for key in keys {
        match quiet {
            true => settings_model::write_quiet(&key, None),
            false => settings_model::remove(&key),
        }
    }
}

fn set(path: &str, value: &Value, quiet: bool) -> Result<(), String> {
    let plugin_path = path.strip_prefix("plugins.").and_then(|rest| rest.split_once('.'));
    let is_node = matches!(path, "plugins" | "notifications" | "cloud")
        || path == "uiElements"
        || path.starts_with("uiElements.") && !path.ends_with(".enabled")
        || path.starts_with("plugins.") && plugin_path.is_none() && path != "plugins.favorites";
    if is_node && let Some(object) = value.as_object() {
        // An assigned object replaces what was there.
        for child in stored_children(path)
            .into_iter()
            .filter(|child| !object.contains_key(child))
        {
            delete(&format!("{path}.{child}"), quiet);
        }
        return object
            .iter()
            .try_for_each(|(key, value)| set(&format!("{path}.{key}"), value, quiet));
    }
    let fits = match plugin_path {
        Some((_, "enabled")) => value.is_boolean(),
        Some((name, _)) => plugins::all()
            .into_iter()
            .find(|plugin| plugin.name == name)
            .and_then(|plugin| plugin.settings.iter().find(|setting| setting.key == path))
            .is_none_or(|setting| setting.accepts(value)),
        None => core_keys()
            .find(|(key, _)| *key == path)
            .is_none_or(|(_, default)| default.accepts(value)),
    };
    if !fits || value.to_string().len() > TEXT_LIMIT {
        return Err(format!("{path} does not take that value"));
    }
    match quiet {
        true => settings_model::write_quiet(path, Some(value.clone())),
        false => settings_model::put(path, value.clone()),
    }
    Ok(())
}

pub fn dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    let path = payload["path"].as_str().unwrap_or_default();
    let quiet = payload["quiet"] == true;
    match op {
        "get" => Ok(get(path)),
        "set" => set(path, &payload["value"], quiet).map(|()| Value::Null),
        "delete" => {
            delete(path, quiet);
            Ok(Value::Null)
        }
        "move" => {
            let to = payload["value"].as_str().ok_or("move expects a target path")?;
            if let Some(value) = settings_model::value(path) {
                settings_model::put(to, value);
                settings_model::remove(path);
            }
            Ok(Value::Null)
        }
        "keys" => Ok(json!({ "value": children(path) })),
        "stored" => Ok(json!({ "value": stored_children(path) })),
        _ => Err(format!("unknown settings op: {op}")),
    }
}
