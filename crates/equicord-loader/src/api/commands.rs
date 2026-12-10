// Cross-plugin slash command registry (mirrors original Equicord's src/api/Commands).
// Each plugin executes its own command handler in its isolated QuickJS sandbox while
// sharing metadata here so `/eqhelp` and `equicord.commands.list()` see all active commands.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct CommandEntry {
    pub owner: String,
    pub name: String,
    pub description: String,
    pub usage: String,
}

static COMMANDS: RwLock<Vec<CommandEntry>> = RwLock::new(Vec::new());
static VERSION: AtomicU64 = AtomicU64::new(0);

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn version() -> u64 {
    VERSION.load(Ordering::Acquire)
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn has_command(name: &str) -> bool {
    let key = name.trim().trim_start_matches('/').to_ascii_lowercase();
    if key.is_empty() {
        return false;
    }
    COMMANDS
        .read()
        .map(|list| list.iter().any(|e| e.name == key))
        .unwrap_or(false)
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn all_entries() -> Vec<CommandEntry> {
    let Ok(list) = COMMANDS.read() else {
        return Vec::new();
    };
    let mut sorted = list.clone();
    sorted.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.owner.cmp(&b.owner)));
    sorted.dedup_by(|a, b| a.name == b.name);
    sorted
}

pub fn register(owner: &str, name: &str, description: &str, usage: &str) {
    let key = name.trim().trim_start_matches('/').to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut list) = COMMANDS.write() {
        list.retain(|e| !(e.owner == owner && e.name == key));
        list.push(CommandEntry {
            owner: owner.to_owned(),
            name: key,
            description: description.to_owned(),
            usage: usage.to_owned(),
        });
        VERSION.fetch_add(1, Ordering::Release);
    }
}

pub fn unregister(owner: &str, name: &str) {
    let key = name.trim().trim_start_matches('/').to_ascii_lowercase();
    if let Ok(mut list) = COMMANDS.write() {
        let before = list.len();
        list.retain(|e| !(e.owner == owner && e.name == key));
        if list.len() != before {
            VERSION.fetch_add(1, Ordering::Release);
        }
    }
}

pub fn clear_owner(owner: &str) {
    if let Ok(mut list) = COMMANDS.write() {
        let before = list.len();
        list.retain(|e| e.owner != owner);
        if list.len() != before {
            VERSION.fetch_add(1, Ordering::Release);
        }
    }
}

pub fn list() -> Value {
    let Ok(list) = COMMANDS.read() else {
        return json!([]);
    };
    let mut sorted = list.clone();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    Value::Array(
        sorted
            .into_iter()
            .map(|e| {
                json!({
                    "plugin": e.owner,
                    "name": e.name,
                    "description": e.description,
                    "usage": e.usage,
                })
            })
            .collect(),
    )
}
