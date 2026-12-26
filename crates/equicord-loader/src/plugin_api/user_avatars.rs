//! UserPFP overrides for avatars rendered by plugin controls.
use std::collections::HashMap;
use std::sync::RwLock;

use serde_json::Value;

use crate::api::{settings_model, state};

static AVATARS: RwLock<Option<HashMap<u64, String>>> = RwLock::new(None);

pub(crate) fn set(args: &Value) -> Result<Value, String> {
    let next = match &args[0] {
        Value::Null => None,
        Value::Object(entries) => Some(
            entries
                .iter()
                .filter_map(|(id, url)| {
                    let url = url.as_str().filter(|url| url.starts_with("https://"))?;
                    Some((id.parse().ok()?, url.to_owned()))
                })
                .collect(),
        ),
        _ => return Err("Expected a map of user IDs to avatar URLs or null".into()),
    };
    *AVATARS.write().unwrap_or_else(|err| err.into_inner()) = next;
    crate::components::gpui::redraw_workspace();
    Ok(Value::Bool(true))
}

pub(crate) fn source(user: u64, original: Option<&str>) -> Option<String> {
    let url = AVATARS
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()?
        .get(&user)?
        .clone();
    if !settings_model::get_or("plugins.UserPFP.enabled", false) {
        return None;
    }
    if original.is_some_and(|src| src.contains("/guilds/"))
        && !settings_model::get_or("plugins.UserPFP.overrideServerAvatars", true)
    {
        return None;
    }
    if settings_model::get_or("plugins.UserPFP.preferNitro", true)
        && (original.is_some_and(|src| src.contains("/a_"))
            || state::query("user", &user.to_string(), "")["avatar"]
                .as_str()
                .is_some_and(|hash| hash.starts_with("a_")))
    {
        return None;
    }
    Some(url)
}
