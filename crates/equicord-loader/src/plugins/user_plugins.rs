use std::fs;
use std::io::Read;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::api::settings_model;
use crate::{bridge, home, plugins};

const LIMIT: u64 = 2 << 20;
const ENTRY: &str = "index.js";

pub(crate) fn allowed() -> bool {
    plugins::is_enabled("UserPluginUploader", false, false)
}

fn root() -> PathBuf {
    home().join("userplugins")
}

fn folder(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|name| {
            (1..=64).contains(&name.len())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        })
        .ok_or_else(|| "Plugin names can only use letters, numbers, dashes and underscores.".to_owned())
}

fn read(folder: &str) -> Option<String> {
    let dir = root().join(folder);
    let path = dir.join(ENTRY);
    if !fs::symlink_metadata(&dir).ok()?.is_dir() || !fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut code = String::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_string(&mut code)
        .ok()?;
    (code.len() as u64 <= LIMIT).then_some(code)
}

pub(crate) fn installed() -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = fs::read_dir(root())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| folder(&Value::from(name.as_str())).is_ok())
        .filter_map(|name| {
            let code = read(&name)?;
            Some((name, code))
        })
        .collect();
    found.sort();
    found
}

fn require_allowed() -> Result<(), String> {
    match allowed() {
        true => Ok(()),
        false => Err("Turn on UserPluginUploader first.".to_owned()),
    }
}

pub(super) fn list(_: &Value) -> Result<Value, String> {
    require_allowed()?;
    Ok(installed()
        .into_iter()
        .map(|(folder, code)| json!({ "folder": folder, "pluginName": bridge::user_plugin_name(&code).ok() }))
        .collect())
}

pub(super) fn source(args: &Value) -> Result<Value, String> {
    require_allowed()?;
    let folder = folder(&args[0])?;
    read(folder)
        .map(Value::from)
        .ok_or_else(|| format!("There's no plugin called {folder} in your userplugins folder."))
}

pub(super) fn install(args: &Value) -> Result<Value, String> {
    require_allowed()?;
    let folder = folder(&args[0])?;
    let code = args[1].as_str().ok_or("That file is not a text file.")?;
    if code.len() as u64 > LIMIT {
        return Err("That file is way too big to be a plugin.".to_owned());
    }
    let name = bridge::user_plugin_name(code)?;
    let dir = root().join(folder);
    let existed = fs::symlink_metadata(&dir).is_ok();
    if existed && args[2] != true {
        return Err(format!("A plugin folder named {folder} already exists."));
    }
    if existed && read(folder).is_none() {
        return Err(format!("{folder} is not a plugin folder that can be replaced."));
    }
    let old = read(folder).and_then(|code| bridge::user_plugin_name(&code).ok());
    if old.as_ref() != Some(&name)
        && (bridge::is_builtin(&name) || plugins::all().iter().any(|plugin| plugin.name == name))
    {
        return Err(format!("A plugin named {name} already exists."));
    }
    let enable = args[3]
        .as_bool()
        .unwrap_or_else(|| old.as_ref().is_none_or(|old| plugins::is_enabled(old, false, false)));

    let staged = dir.join("index.js.new");
    fs::create_dir_all(&dir)
        .and_then(|()| fs::write(&staged, code))
        .and_then(|()| fs::rename(&staged, dir.join(ENTRY)))
        .map_err(|err| format!("Could not save the plugin: {}", err.kind()))?;

    if let Some(old) = old.filter(|old| *old != name) {
        bridge::reload_user_plugin(old, None);
    }
    settings_model::set(&format!("plugins.{name}.enabled"), enable);
    bridge::reload_user_plugin(name.clone(), Some(code));
    Ok(Value::from(name))
}

pub(super) fn remove(args: &Value) -> Result<Value, String> {
    require_allowed()?;
    let folder = folder(&args[0])?;
    let code = read(folder).ok_or_else(|| format!("There's no plugin called {folder} in your userplugins folder."))?;
    let removed = home().join("removed-userplugins");
    let stamp = jiff::Timestamp::now().to_string().replace([':', '.'], "-");
    let target = format!("{folder}-{stamp}");
    fs::create_dir_all(&removed)
        .and_then(|()| fs::rename(root().join(folder), removed.join(&target)))
        .map_err(|err| format!("Could not move the plugin: {}", err.kind()))?;
    if let Ok(name) = bridge::user_plugin_name(&code)
        && !bridge::is_builtin(&name)
    {
        bridge::reload_user_plugin(name, None);
    }
    Ok(Value::from(format!("removed-userplugins/{target}")))
}
