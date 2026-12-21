use crate::api::{datastore, state, styles};
use crate::plugin_api::{audio_player, extensions, notifications};
use serde_json::{Value, json};

pub(super) const METHODS: &[&str] = &[
    "host.log",
    "host.readStorage",
    "host.writeStorage",
    "host.readDataStore",
    "host.writeDataStore",
    "host.styleOp",
    "equicord.audio.soundpacks",
    "equicord.stores.activeChannelId",
    "equicord.stores.windowFocused",
    "equicord.stores.me",
    "equicord.stores.status",
    "equicord.stores.guilds",
    "equicord.stores.channels",
    "equicord.stores.friends",
    "equicord.stores.blocked",
    "equicord.stores.user",
    "equicord.stores.guild",
    "equicord.stores.channel",
    "equicord.stores.relationship",
    "equicord.stores.voiceState",
    "equicord.stores.voiceChannelUsers",
    "equicord.stores.presence",
];

pub(super) fn call(owner: &str, method: &str, args: &[Value]) -> Result<Value, String> {
    match (method, args) {
        ("host.readStorage" | "host.readDataStore", []) => {
            let key = format!(
                "{owner}/{}",
                if method == "host.readStorage" {
                    "storage"
                } else {
                    "data"
                }
            );
            return Ok(datastore::get(Some("stardust"), &key).unwrap_or_else(|| Value::String("{}".into())));
        }
        ("host.writeStorage" | "host.writeDataStore", [Value::String(raw)]) => {
            if raw.len() > 1 << 20 || !matches!(serde_json::from_str::<Value>(raw), Ok(Value::Object(_))) {
                return Err("expected a JSON object up to 1 MiB".into());
            }
            let key = format!(
                "{owner}/{}",
                if method == "host.writeStorage" {
                    "storage"
                } else {
                    "data"
                }
            );
            datastore::set(Some("stardust"), key, Value::String(raw.clone()))?;
            return Ok(Value::Null);
        }
        ("host.log", [Value::String(level), Value::String(message)])
            if matches!(level.as_str(), "info" | "warn" | "error") && message.len() <= 4096 =>
        {
            crate::log(&format!("{owner} {level}: {message:?}"));
            return Ok(Value::Null);
        }
        ("host.styleOp", [Value::String(action), Value::String(raw)]) if raw.len() <= 256 << 10 => {
            let payload: Value = serde_json::from_str(raw).map_err(|_| "invalid style request")?;
            let id = payload["id"].as_str().unwrap_or_default().trim();
            if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
                return Err("invalid style id".into());
            }
            let ok = match action.as_str() {
                "register" => {
                    let css = payload["css"].as_str().ok_or("missing stylesheet")?;
                    if css.len() > 128 << 10 {
                        return Err("stylesheet too large".into());
                    }
                    let list = styles::list_styles();
                    let others = list
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|style| style["owner"] == owner && style["id"] != id);
                    if others.count() >= 32 {
                        return Err("plugin style limit exceeded".into());
                    }
                    styles::register_style(owner, id, css)?;
                    true
                }
                "unregister" => styles::unregister_style(owner, id),
                "setEnabled" => {
                    styles::set_style_enabled(owner, id, payload["enabled"].as_bool().ok_or("missing enabled flag")?)
                }
                _ => return Err("unsupported style operation".into()),
            };
            return Ok(Value::String(json!({"ok":ok}).to_string()));
        }
        ("equicord.audio.soundpacks", []) => return Ok(json!(audio_player::soundpacks())),
        ("equicord.stores.activeChannelId", []) => {
            let id = extensions::live_context().channel_id;
            return Ok(json!((id != 0).then(|| id.to_string())));
        }
        ("equicord.stores.windowFocused", []) => return Ok(json!(notifications::card::focused())),
        _ => {}
    }

    let op = method
        .strip_prefix("equicord.stores.")
        .ok_or("unsupported host request")?;
    let (query, arg) = match (op, args) {
        ("me" | "status" | "guilds" | "channels", []) | ("channels", [Value::Null]) => (op, ""),
        ("friends", []) => ("relationships", "1"),
        ("blocked", []) => ("relationships", "2"),
        (
            "user" | "guild" | "channel" | "channels" | "relationship" | "voiceState" | "voiceChannelUsers"
            | "presence",
            [Value::String(id)],
        ) if !id.is_empty()
            && id.len() <= 20
            && id.bytes().all(|b| b.is_ascii_digit())
            && id.parse::<u64>().is_ok() =>
        {
            (op, id.as_str())
        }
        _ => return Err("unsupported store request".into()),
    };
    let raw = state::query_json(query, arg, "");
    if raw.len() > 4 << 20 {
        return Err("store response too large".into());
    }
    let mut value: Value = serde_json::from_str(&raw).map_err(|_| "invalid store response")?;
    let records = match &mut value {
        Value::Array(records) => records.as_mut_slice(),
        other => std::slice::from_mut(other),
    };
    for record in records {
        let Some(fields) = record.as_object_mut() else { continue };
        let allowed: &[&str] = match query {
            "me" | "user" => &[
                "id",
                "username",
                "global_name",
                "avatar",
                "discriminator",
                "bot",
                "flags",
                "public_flags",
                "banner",
                "accent_color",
            ],
            "guild" | "guilds" => &[
                "id",
                "name",
                "icon",
                "owner_id",
                "channel_ids",
                "features",
                "member_count",
            ],
            "channel" | "channels" => &[
                "id",
                "guild_id",
                "name",
                "parent_id",
                "type",
                "position",
                "flags",
                "nsfw",
            ],
            "relationship" | "relationships" => &["id", "type", "nickname"],
            "voiceState" | "voiceChannelUsers" => &[
                "user_id",
                "guild_id",
                "channel_id",
                "mute",
                "deaf",
                "self_mute",
                "self_deaf",
                "self_video",
                "self_stream",
                "suppress",
            ],
            _ => &["user_id", "status", "activities"],
        };
        fields.retain(|key, _| allowed.contains(&key.as_str()));
        if let Some(Value::Array(activities)) = fields.get_mut("activities") {
            for activity in activities {
                if let Some(obj) = activity.as_object_mut() {
                    obj.retain(|key, _| {
                        matches!(
                            key.as_str(),
                            "name" | "type" | "application_id" | "state" | "details" | "created_at"
                        )
                    });
                }
            }
        }
    }
    Ok(value)
}

pub(super) fn release(owner: &str) {
    styles::clear_owner(owner);
}
