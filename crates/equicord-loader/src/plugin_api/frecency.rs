use std::sync::RwLock;

use serde_json::{Value, json};

use crate::bridge::b64_decode;

static PROTO: RwLock<Option<Vec<u8>>> = RwLock::new(None);

fn varint(buf: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = buf.split_first()?;
        *buf = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

type Record<'a> = (u64, &'a [u8], &'a [u8]);

fn records(mut buf: &[u8]) -> Vec<Record<'_>> {
    let mut out = Vec::new();
    loop {
        let start = buf;
        let Some(tag) = varint(&mut buf) else { break };
        let len = match tag & 7 {
            0 => buf.iter().position(|b| b & 0x80 == 0).map(|i| i + 1),
            1 => Some(8),
            2 => varint(&mut buf).and_then(|n| usize::try_from(n).ok()),
            5 => Some(4),
            _ => None,
        };
        let Some(data) = len.and_then(|len| buf.get(..len)) else {
            break;
        };
        buf = &buf[data.len()..];
        out.push((tag >> 3, data, &start[..start.len() - buf.len()]));
    }
    out
}

pub fn ingest(event: &str, data: &Value) {
    let Ok(mut guard) = PROTO.write() else { return };
    if event == "READY" {
        *guard = None;
        return;
    }
    let settings = data.get("settings").unwrap_or(data);
    if event != "USER_SETTINGS_PROTO_UPDATE" || settings["type"].as_u64() != Some(2) {
        return;
    }
    let Some(proto) = settings["proto"].as_str() else {
        return;
    };
    let update = b64_decode(proto);
    if !data["partial"].as_bool().unwrap_or_default() {
        *guard = Some(update);
        return;
    }
    let Some(old) = guard.as_ref() else { return };
    let changed: Vec<u64> = records(&update).iter().map(|r| r.0).collect();
    let mut merged: Vec<u8> = records(old)
        .iter()
        .filter(|r| !changed.contains(&r.0))
        .flat_map(|r| r.2.iter().copied())
        .collect();
    merged.extend_from_slice(&update);
    *guard = Some(merged);
}

pub fn set(proto: &str) {
    if let Ok(mut guard) = PROTO.write() {
        *guard = Some(b64_decode(proto));
    }
}

pub fn emoji_order(ids: &[String]) -> String {
    use super::user_settings::proto::put_len;

    let mut items = Vec::new();
    for id in ids {
        put_len(&mut items, 1, id.as_bytes());
    }
    let mut patch = Vec::new();
    put_len(&mut patch, 5, &items);
    crate::api::local_net::base64_encode(&patch)
}

/// Patch only the GIF favourites field. Retain unknown fields and existing
/// entries byte for byte. Refuse to rewrite an incomplete settings snapshot.
pub fn gif_patch(input: &Value) -> Option<String> {
    use super::user_settings::proto::{put_len, put_varint};
    fn checked(buf: &[u8]) -> Option<Vec<Record<'_>>> {
        let fields = records(buf);
        (fields.iter().map(|r| r.2.len()).sum::<usize>() == buf.len()).then_some(fields)
    }
    let url = input["url"].as_str()?.strip_prefix("https://")?;
    if url.is_empty() || url.len() > 4096 {
        return None;
    }
    let url = input["url"].as_str()?;
    let add = input["favorite"].as_bool()?;
    let proto = PROTO.read().ok()?.clone()?;
    if proto.is_empty() {
        return None;
    }
    let mut items = Vec::new();
    let mut order = 0;
    let mut found = false;
    for (_, data, _) in checked(&proto)?.into_iter().filter(|r| r.0 == 2) {
        for (field, bytes, raw) in checked(data)? {
            if field == 1 {
                let entry = checked(bytes)?;
                let key = entry.iter().rfind(|r| r.0 == 1)?.1;
                if key == url.as_bytes() {
                    found = true;
                    continue;
                }
                for (_, value, _) in entry.into_iter().filter(|r| r.0 == 2) {
                    for (_, mut n, _) in checked(value)?.into_iter().filter(|r| r.0 == 5) {
                        order = order.max(varint(&mut n)?);
                    }
                }
            }
            items.extend_from_slice(raw);
        }
    }
    if add == found {
        return Some(String::new());
    }
    if add {
        let src = input["src"].as_str()?.as_bytes();
        if !src.starts_with(b"https://") || src.len() > 4096 || order >= u64::from(u32::MAX) {
            return None;
        }
        let mut value = Vec::new();
        put_len(&mut value, 2, src);
        for (key, n) in [
            (1, input["format"].as_u64()?.clamp(1, 2)),
            (3, input["width"].as_u64()?.clamp(1, 65535)),
            (4, input["height"].as_u64()?.clamp(1, 65535)),
            (5, order + 1),
        ] {
            put_varint(&mut value, key << 3);
            put_varint(&mut value, n);
        }
        let mut entry = Vec::new();
        put_len(&mut entry, 1, url.as_bytes());
        put_len(&mut entry, 2, &value);
        put_len(&mut items, 1, &entry);
    }
    let mut patch = Vec::new();
    put_len(&mut patch, 2, &items);
    Some(crate::api::local_net::base64_encode(&patch))
}

pub fn current() -> String {
    let Some(proto) = PROTO.read().ok().and_then(|g| g.clone()) else {
        return "null".to_owned();
    };
    let fields = records(&proto);
    let mut channels = serde_json::Map::new();
    for (_, entry, _) in fields
        .iter()
        .filter(|r| r.0 == 12 && r.2[0] & 7 == 2)
        .flat_map(|r| records(r.1))
        .filter(|r| r.0 == 1 && r.2[0] & 7 == 2)
    {
        let entry = records(entry);
        let Some(id) = entry
            .iter()
            .rfind(|r| r.0 == 1 && r.2[0] & 7 == 1)
            .and_then(|r| r.1.try_into().ok())
            .map(u64::from_le_bytes)
        else {
            continue;
        };
        let uses = entry
            .iter()
            .filter(|r| r.0 == 2 && r.2[0] & 7 == 2)
            .flat_map(|r| records(r.1))
            .filter(|r| r.0 == 1 && r.2[0] & 7 == 0)
            .filter_map(|r| varint(&mut { r.1 }).and_then(|v| u32::try_from(v).ok()))
            .next_back()
            .unwrap_or_default();
        channels.insert(id.to_string(), json!({ "totalUses": uses }));
    }
    let channels = Value::Object(channels);
    let mut usage = format!(r#","guildAndChannelFrecency":{{"guildAndChannels":{channels}}}"#);
    for (number, key, collection) in [
        (6, "emojiFrecency", "emojis"),
        (13, "emojiReactionFrecency", "emojis"),
    ] {
        if !fields.iter().any(|r| r.0 == number) {
            continue;
        }
        let mut totals = serde_json::Map::new();
        for (_, entry, _) in fields
            .iter()
            .filter(|r| r.0 == number)
            .flat_map(|r| records(r.1))
            .filter(|r| r.0 == 1)
        {
            let entry = records(entry);
            let Some((_, bytes, _)) = entry.iter().rfind(|r| r.0 == 1) else {
                continue;
            };
            let id = {
                let Ok(emoji) = std::str::from_utf8(bytes) else {
                    continue;
                };
                emoji.to_owned()
            };
            let total = entry
                .iter()
                .filter(|r| r.0 == 2)
                .flat_map(|r| records(r.1))
                .filter(|r| r.0 == 1)
                .filter_map(|r| varint(&mut { r.1 }))
                .next_back()
                .unwrap_or_default();
            totals.insert(id, json!({ "totalUses": total as u32 }));
        }
        usage.push_str(&format!(r#","{key}":{{"{collection}":{}}}"#, Value::Object(totals)));
    }
    {
        let emojis: Vec<_> = fields
            .iter()
            .filter(|r| r.0 == 5)
            .flat_map(|r| records(r.1))
            .filter(|r| r.0 == 1)
            .filter_map(|r| std::str::from_utf8(r.1).ok())
            .collect();
        usage.push_str(&format!(r#","favoriteEmojis":{{"emojis":{}}}"#, json!(emojis)));
    }
    let favorites: Vec<_> = fields
        .into_iter()
        .filter(|r| r.0 == 2)
        .flat_map(|r| records(r.1))
        .collect();
    let hide_tooltip = favorites
        .iter()
        .rfind(|r| r.0 == 2)
        .and_then(|r| varint(&mut { r.1 }))
        .is_some_and(|v| v != 0);
    let mut gifs: Vec<(String, Value)> = Vec::new();
    for (_, entry, _) in favorites.iter().filter(|r| r.0 == 1) {
        let entry = records(entry);
        let url = entry
            .iter()
            .rfind(|r| r.0 == 1)
            .map_or_else(String::new, |r| String::from_utf8_lossy(r.1).into_owned());
        let mut gif = json!({ "format": 0, "src": "", "width": 0, "height": 0, "order": 0 });
        for (number, mut data, _) in entry.iter().filter(|r| r.0 == 2).flat_map(|r| records(r.1)) {
            let Some(&key) = ["format", "src", "width", "height", "order"].get(number.wrapping_sub(1) as usize) else {
                continue;
            };
            gif[key] = if number == 2 {
                json!(String::from_utf8_lossy(data))
            } else {
                json!(varint(&mut data).unwrap_or_default() as u32)
            };
        }
        gifs.retain(|(seen, _)| *seen != url);
        gifs.push((url, gif));
    }
    let gifs: Vec<String> = gifs.iter().map(|(url, gif)| format!("{}:{gif}", json!(url))).collect();
    format!(
        r#"{{"favoriteGifs":{{"gifs":{{{}}},"hideTooltip":{hide_tooltip}}}{usage}}}"#,
        gifs.join(",")
    )
}

#[cfg(test)]
pub fn reset() {
    if let Ok(mut guard) = PROTO.write() {
        *guard = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::local_net::base64_encode;

    fn len(number: u8, payload: &[u8]) -> Vec<u8> {
        [vec![number << 3 | 2, payload.len() as u8], payload.to_vec()].concat()
    }

    fn gif(url: &str, src: &str, order: u8) -> Vec<u8> {
        let value = [
            vec![0x08, 2],
            len(2, src.as_bytes()),
            vec![0x18, 0x80, 0x02, 0x20, 100, 0x28, order],
        ]
        .concat();
        len(1, &[len(1, url.as_bytes()), len(2, &value)].concat())
    }

    #[test]
    fn channel_frecency_keeps_snowflakes_and_survives_unrelated_updates() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let id = 1234567890123456789u64;
        let entry = [vec![9], id.to_le_bytes().to_vec(), len(2, &[8, 0xac, 2, 24, 3])].concat();
        set(&base64_encode(&len(12, &[len(1, &entry), len(1, &[8, 9])].concat())));
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({
                "settings": {"type":2,"proto":emoji_order(&["wave".into()])}, "partial":true
            }),
        );
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(
            value["guildAndChannelFrecency"]["guildAndChannels"],
            json!({"1234567890123456789":{"totalUses":300}})
        );
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({
                "settings": {"type":2,"proto":base64_encode(&len(12, &[]))}, "partial":true
            }),
        );
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(value["guildAndChannelFrecency"]["guildAndChannels"], json!({}));
        assert_eq!(value["favoriteEmojis"]["emojis"], json!(["wave"]));
        reset();
    }

    #[test]
    fn favorite_emoji_order_and_reaction_counts_survive_partial_updates() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let favorites = len(5, &[len(1, b"123456789012345678"), len(1, "👍".as_bytes())].concat());
        let entry = |count| len(1, &[len(1, "👍".as_bytes()), len(2, &[8, count])].concat());
        set(&base64_encode(
            &[favorites, len(6, &entry(5)), len(13, &entry(9))].concat(),
        ));
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(value["favoriteEmojis"]["emojis"], json!(["123456789012345678", "👍"]));
        assert_eq!(value["emojiFrecency"]["emojis"]["👍"]["totalUses"], 5);
        assert_eq!(value["emojiReactionFrecency"]["emojis"]["👍"]["totalUses"], 9);
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({ "type": 2, "partial": true, "proto": "KgA=" }),
        );
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(value["favoriteEmojis"]["emojis"], json!([]));
        assert_eq!(value["emojiReactionFrecency"]["emojis"]["👍"]["totalUses"], 9);
        reset();
    }

    #[test]
    fn channel_totals_keep_exact_ids_across_partial_gif_updates() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let id = 1234567890123456789_u64;
        let entry = [vec![9], id.to_le_bytes().to_vec(), len(2, &[8, 172, 2])].concat();
        set(&base64_encode(&len(12, &len(1, &entry))));
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({ "type": 2, "partial": true, "proto": "EgA=" }),
        );
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(
            value["guildAndChannelFrecency"]["guildAndChannels"][id.to_string()]["totalUses"],
            300
        );
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({ "type": 2, "partial": true, "proto": "YgA=" }),
        );
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(value["guildAndChannelFrecency"]["guildAndChannels"], json!({}));
        reset();
    }

    #[test]
    fn favorite_gif_round_trip_preserves_other_entries() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let initial = [18, 2, 16, 1];
        set(&crate::api::local_net::base64_encode(&initial));
        let mut input = json!({"favorite":true,"url":"https://example.org/a.gif","src":"https://example.org/a.gif","width":96,"height":72,"format":1});
        let first = gif_patch(&input).unwrap();
        set(&first);
        assert_eq!(gif_patch(&input).unwrap(), "");
        input["url"] = json!("https://example.org/b.gif");
        set(&gif_patch(&input).unwrap());
        input["favorite"] = json!(false);
        assert_eq!(gif_patch(&input).unwrap(), first);
        set(&crate::api::local_net::base64_encode(&[18, 4, 1]));
        assert!(gif_patch(&input).is_none());
        ingest("READY", &Value::Null);
    }

    #[test]
    fn decodes_favorite_gifs_in_wire_order_and_merges_partial_updates() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        reset();
        let favorites = len(
            2,
            &[
                gif("https://b.gif", "https://b.mp4", 2),
                gif("https://a.gif", "https://a.mp4", 1),
                vec![0x10, 1],
            ]
            .concat(),
        );
        let versions = len(1, &[0x08, 1]);
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({ "settings": { "type": 2, "proto": base64_encode(&[versions.clone(), favorites].concat()) }, "partial": false }),
        );
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(value["favoriteGifs"]["hideTooltip"], true);
        assert_eq!(
            value["favoriteGifs"]["gifs"]["https://b.gif"],
            json!({ "format": 2, "src": "https://b.mp4", "width": 256, "height": 100, "order": 2 })
        );
        assert!(current().find("https://b.gif").unwrap() < current().find("https://a.gif").unwrap());

        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({ "settings": { "type": 1, "proto": base64_encode(&len(2, &[])) }, "partial": true }),
        );
        let partial = len(2, &gif("https://c.gif", "https://c.mp4", 3));
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({ "settings": { "type": 2, "proto": base64_encode(&partial) }, "partial": true }),
        );
        assert_eq!(PROTO.read().unwrap().clone().unwrap(), [versions, partial].concat());
        let value: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(value["favoriteGifs"]["gifs"].as_object().unwrap().len(), 1);
        assert_eq!(value["favoriteGifs"]["hideTooltip"], false);

        ingest("READY", &json!({}));
        assert_eq!(current(), "null");
        set("");
        let emojis = len(5, &[len(1, b"wave"), len(1, b"123456789012345678")].concat());
        assert_eq!(
            emoji_order(&["wave".into(), "123456789012345678".into()]),
            base64_encode(&emojis)
        );
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({
                "settings": { "type": 2, "proto": base64_encode(&emojis) }, "partial": true
            }),
        );
        let current: Value = serde_json::from_str(&current()).unwrap();
        assert_eq!(current["favoriteGifs"], json!({"gifs":{},"hideTooltip":false}));
        assert_eq!(
            current["favoriteEmojis"]["emojis"],
            json!(["wave", "123456789012345678"])
        );
        reset();
    }
}
