// Profile badge registry matching Equicord's @api/Badges.
// Combines remote Equicord/Vencord donor badges (ingested by api/recognition.rs),
// built-in Equicord Contributor badges, and plugin-registered badges.

use std::collections::HashMap;
use std::sync::RwLock;

use serde_json::{json, Value};

const EQUICORD_CONTRIBUTORS: &[u64] = include!("contributors_equicord.rs");
const VENCORD_CONTRIBUTORS: &[u64] = include!("contributors_vencord.rs");
const EQUICORD_CONTRIBUTOR_ICON: &str = "https://equicord.org/assets/favicon.png";
const EQUICORD_CONTRIBUTOR_LINK: &str = "https://github.com/Equicord/Equicord/graphs/contributors";
const VENCORD_CONTRIBUTOR_ICON: &str = "https://vencord.dev/assets/favicon.png";
const VENCORD_CONTRIBUTOR_LINK: &str = "https://github.com/Vendicated/Vencord/graphs/contributors";

#[derive(Clone, Debug)]
pub struct RemoteBadge {
    pub tooltip: String,
    pub badge: String,
}

#[derive(Clone, Debug)]
pub struct PluginBadge {
    pub id: String,
    pub owner: String,
    pub description: String,
    pub icon_src: String,
    pub link: Option<String>,
    // 0 = START, 1 = END (matching original BadgePosition)
    pub position: u8,
    // None => applies to every user; Some(ids) => applies only to matching user IDs
    pub user_ids: Option<Vec<String>>,
}

#[derive(Default)]
struct Registry {
    equicord_donors: HashMap<String, Vec<RemoteBadge>>,
    vencord_donors: HashMap<String, Vec<RemoteBadge>>,
    plugin_badges: Vec<PluginBadge>,
}

static REGISTRY: RwLock<Option<Registry>> = RwLock::new(None);

fn with_write<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    let mut guard = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let reg = guard.get_or_insert_with(Registry::default);
    f(reg)
}

fn with_read<R>(f: impl FnOnce(&Registry) -> R) -> R {
    let guard = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(reg) => f(reg),
        None => f(&Registry::default()),
    }
}

fn parse_donor_json(bytes: &[u8]) -> HashMap<String, Vec<RemoteBadge>> {
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(bytes) else {
        return HashMap::new();
    };
    let mut out = HashMap::with_capacity(root.len());
    for (user_id, entry) in root {
        let mut badges = Vec::new();
        for item in entry.as_array().into_iter().flatten() {
            let tooltip = item["tooltip"].as_str().unwrap_or_default().to_owned();
            let badge = item["badge"].as_str().unwrap_or_default().to_owned();
            if !badge.is_empty() {
                badges.push(RemoteBadge { tooltip, badge });
            }
        }
        if !badges.is_empty() {
            out.insert(user_id, badges);
        }
    }
    out
}

pub fn ingest_equicord_donors(bytes: &[u8]) {
    let parsed = parse_donor_json(bytes);
    if !parsed.is_empty() {
        with_write(|reg| reg.equicord_donors = parsed);
    }
}

pub fn ingest_vencord_donors(bytes: &[u8]) {
    let parsed = parse_donor_json(bytes);
    if !parsed.is_empty() {
        with_write(|reg| reg.vencord_donors = parsed);
    }
}

pub fn register(owner: &str, def: &Value) -> Result<(), String> {
    let id = def["id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("badge.id is required")?
        .to_owned();
    let description = def["description"].as_str().unwrap_or_default().to_owned();
    let icon_src = def["iconSrc"].as_str().unwrap_or_default().to_owned();
    let link = def["link"].as_str().map(str::to_owned);
    let position = def["position"].as_u64().map_or(1, |v| u8::from(v != 0));
    let user_ids = def["userIds"].as_array().map(|arr| {
        arr.iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    });
    with_write(|reg| {
        reg.plugin_badges.retain(|b| !(b.owner == owner && b.id == id));
        reg.plugin_badges.push(PluginBadge {
            id,
            owner: owner.to_owned(),
            description,
            icon_src,
            link,
            position,
            user_ids,
        });
    });
    Ok(())
}

pub fn unregister(owner: &str, id: &str) -> bool {
    with_write(|reg| {
        let before = reg.plugin_badges.len();
        reg.plugin_badges.retain(|b| !(b.owner == owner && b.id == id));
        reg.plugin_badges.len() != before
    })
}

pub fn clear_owner(owner: &str) {
    with_write(|reg| reg.plugin_badges.retain(|b| b.owner != owner));
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[derive(Clone, Debug)]
pub struct NativeBadge {
    pub description: String,
    pub icon_src: String,
    pub position: u8,
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn native_entries_for_user(user_id: &str) -> Vec<NativeBadge> {
    with_read(|reg| {
        let mut out: Vec<NativeBadge> = Vec::new();
        if let Some(list) = reg.equicord_donors.get(user_id) {
            for b in list {
                out.push(NativeBadge {
                    description: if b.tooltip.is_empty() {
                        "Equicord Donor".to_owned()
                    } else {
                        b.tooltip.clone()
                    },
                    icon_src: b.badge.clone(),
                    position: 0,
                });
            }
        }
        if let Some(list) = reg.vencord_donors.get(user_id) {
            for b in list {
                out.push(NativeBadge {
                    description: if b.tooltip.is_empty() {
                        "Vencord Donor".to_owned()
                    } else {
                        b.tooltip.clone()
                    },
                    icon_src: b.badge.clone(),
                    position: 0,
                });
            }
        }
        if let Ok(id) = user_id.parse::<u64>() {
            if EQUICORD_CONTRIBUTORS.binary_search(&id).is_ok() {
                out.push(NativeBadge {
                    description: "Equicord Contributor".to_owned(),
                    icon_src: EQUICORD_CONTRIBUTOR_ICON.to_owned(),
                    position: 0,
                });
            }
            if VENCORD_CONTRIBUTORS.binary_search(&id).is_ok() {
                out.push(NativeBadge {
                    description: "Vencord Contributor".to_owned(),
                    icon_src: VENCORD_CONTRIBUTOR_ICON.to_owned(),
                    position: 0,
                });
            }
        }
        for pos in [0u8, 1u8] {
            for b in &reg.plugin_badges {
                if b.position != pos || b.icon_src.is_empty() {
                    continue;
                }
                if let Some(ids) = &b.user_ids {
                    if !ids.iter().any(|id| id == user_id) {
                        continue;
                    }
                }
                out.push(NativeBadge {
                    description: if b.description.is_empty() {
                        b.owner.clone()
                    } else {
                        b.description.clone()
                    },
                    icon_src: b.icon_src.clone(),
                    position: b.position,
                });
            }
        }
        out
    })
}

pub fn get_for_user(user_id: &str) -> Value {
    with_read(|reg| {
        let mut out: Vec<Value> = Vec::new();
        // Priority order matches original Equicord's src/api/Badges.ts:
        // Equicord donor -> Vencord donor -> Contributor -> START plugin badges -> END plugin badges.
        if let Some(list) = reg.equicord_donors.get(user_id) {
            for b in list {
                out.push(json!({
                    "id": format!("equicord-donor:{}", b.tooltip),
                    "description": b.tooltip,
                    "iconSrc": b.badge,
                    "source": "equicord_donor",
                    "position": 0,
                }));
            }
        }
        if let Some(list) = reg.vencord_donors.get(user_id) {
            for b in list {
                out.push(json!({
                    "id": format!("vencord-donor:{}", b.tooltip),
                    "description": b.tooltip,
                    "iconSrc": b.badge,
                    "source": "vencord_donor",
                    "position": 0,
                }));
            }
        }
        if let Ok(id) = user_id.parse::<u64>() {
            if EQUICORD_CONTRIBUTORS.binary_search(&id).is_ok() {
                out.push(json!({
                    "id": "equicord-contributor",
                    "description": "Equicord Contributor",
                    "iconSrc": EQUICORD_CONTRIBUTOR_ICON,
                    "link": EQUICORD_CONTRIBUTOR_LINK,
                    "source": "contributor",
                    "position": 0,
                }));
            }
            if VENCORD_CONTRIBUTORS.binary_search(&id).is_ok() {
                out.push(json!({
                    "id": "vencord-contributor",
                    "description": "Vencord Contributor",
                    "iconSrc": VENCORD_CONTRIBUTOR_ICON,
                    "link": VENCORD_CONTRIBUTOR_LINK,
                    "source": "vencord_contributor",
                    "position": 0,
                }));
            }
        }
        let matching = reg.plugin_badges.iter().filter(|b| {
            b.user_ids
                .as_ref()
                .is_none_or(|ids| ids.iter().any(|id| id == user_id))
        });
        for b in matching.clone().filter(|b| b.position == 0) {
            out.push(json!({
                "id": b.id,
                "owner": b.owner,
                "description": b.description,
                "iconSrc": b.icon_src,
                "link": b.link,
                "source": "plugin",
                "position": 0,
            }));
        }
        for b in matching.filter(|b| b.position != 0) {
            out.push(json!({
                "id": b.id,
                "owner": b.owner,
                "description": b.description,
                "iconSrc": b.icon_src,
                "link": b.link,
                "source": "plugin",
                "position": 1,
            }));
        }
        Value::Array(out)
    })
}

pub fn list_plugin_badges() -> Value {
    with_read(|reg| {
        Value::Array(
            reg.plugin_badges
                .iter()
                .map(|b| {
                    json!({
                        "id": b.id,
                        "owner": b.owner,
                        "description": b.description,
                        "iconSrc": b.icon_src,
                        "link": b.link,
                        "position": b.position,
                        "userIds": b.user_ids,
                    })
                })
                .collect(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn donor_and_plugin_badges_resolve_in_order_and_clean_up() {
        let sample = br#"{"12345":[{"tooltip":"Equicord Donor","badge":"https://example.com/eq.png"}]}"#;
        ingest_equicord_donors(sample);
        register(
            "TestPlugin",
            &json!({
                "id": "custom-start",
                "description": "Custom Start",
                "iconSrc": "https://example.com/s.png",
                "position": 0,
                "userIds": ["12345"]
            }),
        )
        .unwrap();
        register(
            "TestPlugin",
            &json!({
                "id": "custom-end",
                "description": "Custom End",
                "iconSrc": "https://example.com/e.png",
                "position": 1
            }),
        )
        .unwrap();

        let badges = get_for_user("12345");
        let ids: Vec<&str> = badges
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["id"].as_str())
            .collect();
        assert_eq!(ids[0], "equicord-donor:Equicord Donor");
        assert!(ids.contains(&"custom-start"));
        assert!(ids.contains(&"custom-end"));
        assert!(ids.iter().position(|&x| x == "custom-start") < ids.iter().position(|&x| x == "custom-end"));

        // Different user only sees global (no userIds filter) badge.
        let other = get_for_user("99999");
        let other_ids: Vec<&str> = other
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["id"].as_str())
            .collect();
        assert!(!other_ids.contains(&"custom-start"));
        assert!(other_ids.contains(&"custom-end"));

        clear_owner("TestPlugin");
        assert!(list_plugin_badges()
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["owner"] != "TestPlugin"));
    }
}
