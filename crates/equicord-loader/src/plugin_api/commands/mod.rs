pub mod picker;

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
    pub options: Vec<CommandOption>,
}

#[derive(Clone, Debug)]
pub struct CommandOption {
    pub name: String,
    pub description: String,
    pub kind: u8,
    pub required: bool,
}

pub const SUB_COMMAND: u8 = 1;

fn options(definition: &Value) -> Vec<CommandOption> {
    definition["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| {
            let choices: Vec<&str> = option["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|choice| choice["name"].as_str())
                .collect();
            let description = option["description"].as_str().unwrap_or_default();
            Some(CommandOption {
                name: option["name"].as_str()?.to_owned(),
                description: if choices.is_empty() {
                    description.to_owned()
                } else {
                    format!("{description} ({})", choices.join(", "))
                },
                kind: option["type"].as_u64().and_then(|kind| kind.try_into().ok())?,
                required: option["required"].as_bool().unwrap_or(false),
            })
        })
        .collect()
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
    sorted
}

pub fn register(owner: &str, name: &str, definition: &Value) -> bool {
    let Ok(mut list) = COMMANDS.write() else {
        return false;
    };
    if list.iter().any(|entry| entry.name == name) {
        return false;
    }
    let options = options(definition);
    let usage = definition["usage"].as_str().map(str::to_owned).unwrap_or_else(|| {
        options.iter().fold(format!("/{name}"), |usage, option| {
            if option.required || option.kind == SUB_COMMAND {
                format!("{usage} <{}>", option.name)
            } else {
                format!("{usage} [{}]", option.name)
            }
        })
    });
    list.push(CommandEntry {
        owner: owner.to_owned(),
        name: name.to_owned(),
        description: definition["description"].as_str().unwrap_or_default().to_owned(),
        usage,
        options,
    });
    VERSION.fetch_add(1, Ordering::Release);
    true
}

pub fn unregister(owner: &str, name: &str) {
    if let Ok(mut list) = COMMANDS.write() {
        let before = list.len();
        list.retain(|e| !(e.owner == owner && e.name == name));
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
