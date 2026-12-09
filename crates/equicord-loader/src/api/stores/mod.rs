// A mirror of the client state for plugins, kept from the gateway events Phoenix
// gets. The gateway thread only queues the event, a worker parses and applies it.

mod mirror;
mod permissions;

use std::sync::mpsc::{channel, Sender};
use std::sync::{Condvar, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use discord_types::shared::gateway::*;
use discord_types::shared::ids::{ChannelId, ChannelMarker, GuildMarker, Id, MessageMarker, UserId};
use discord_types::shared::permissions::Permissions;
use discord_types::shared::relationship::RelationshipType;
use serde_json::Value;

use crate::api::gateway;
use crate::api::recognition::{Db, SQLITE_OPEN_READONLY};
use crate::log;
use discord_types::stores::cache::{guild_key, guild_rows};
use mirror::{Now, State};

pub const EVENTS: [&str; 37] = [
    READY,
    READY_SUPPLEMENTAL,
    GUILD_CREATE,
    GUILD_UPDATE,
    GUILD_DELETE,
    CHANNEL_CREATE,
    CHANNEL_UPDATE,
    CHANNEL_DELETE,
    CHANNEL_RECIPIENT_ADD,
    CHANNEL_RECIPIENT_REMOVE,
    THREAD_CREATE,
    THREAD_UPDATE,
    THREAD_DELETE,
    THREAD_LIST_SYNC,
    GUILD_MEMBER_ADD,
    GUILD_MEMBER_UPDATE,
    GUILD_MEMBER_REMOVE,
    GUILD_MEMBERS_CHUNK,
    GUILD_MEMBER_LIST_UPDATE,
    GUILD_ROLE_CREATE,
    GUILD_ROLE_UPDATE,
    GUILD_ROLE_DELETE,
    PRESENCE_UPDATE,
    VOICE_STATE_UPDATE,
    RELATIONSHIP_ADD,
    RELATIONSHIP_UPDATE,
    RELATIONSHIP_REMOVE,
    USER_UPDATE,
    USER_GUILD_SETTINGS_UPDATE,
    TYPING_START,
    MESSAGE_CREATE,
    MESSAGE_UPDATE,
    MESSAGE_DELETE,
    MESSAGE_DELETE_BULK,
    MESSAGE_REACTION_ADD,
    MESSAGE_REACTION_REMOVE,
    MESSAGE_ACK,
];

const CACHE_RETRIES: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];
const CATCH_UP: Duration = Duration::from_millis(100);

static STATE: LazyLock<RwLock<State>> = LazyLock::new(RwLock::default);
static QUEUE: Mutex<Option<Sender<(&'static str, String)>>> = Mutex::new(None);
static PROGRESS: Mutex<(u64, u64)> = Mutex::new((0, 0));
static APPLIED: Condvar = Condvar::new();

// Phoenix keeps the guilds of its last session in its cache database, which
// READY then only updates.
fn fill_from_cache(ready: &mut Value) -> Option<(usize, usize)> {
    let user: UserId = ready["user"]["id"].as_str()?.parse().ok()?;
    let path = crate::phoenix_dir()?
        .join("store")
        .join(user.to_string())
        .join("cache.sqlite");
    let path = std::ffi::CString::new(path.to_str()?).ok()?;
    let db = Db::open(&path, SQLITE_OPEN_READONLY)?;
    let json = |bytes: Vec<u8>| serde_json::from_slice::<Value>(&bytes).ok();
    let mut users: Vec<Value> = db
        .values(c"SELECT v FROM users", &[])
        .into_iter()
        .filter_map(json)
        .collect();
    if let Some(sent) = ready["users"].as_array_mut() {
        users.append(sent);
    }
    ready["users"] = Value::Array(users);
    let mut cached = |guild| {
        let key = guild_key(guild);
        let mut row = db
            .values(c"SELECT v FROM guilds WHERE k = ?1", &[key.as_bytes()])
            .into_iter()
            .find_map(json)?;
        let (start, end) = guild_rows(guild);
        let rows = |sql: &std::ffi::CStr| -> Value {
            db.values(sql, &[start.as_bytes(), end.as_bytes()])
                .into_iter()
                .filter_map(json)
                .collect()
        };
        row["channels"] = rows(c"SELECT v FROM channels WHERE k > ?1 AND k < ?2");
        row["members"] = rows(c"SELECT v FROM members WHERE k > ?1 AND k < ?2");
        Some(row)
    };
    // A guild's rows can be missing from the cache for a moment while Phoenix takes in READY.
    let mut total = 0;
    for wait in CACHE_RETRIES {
        std::thread::sleep(wait);
        let (filled, missing) = mirror::fill_partial(ready, &mut cached);
        total += filled;
        if missing == 0 || wait == CACHE_RETRIES[CACHE_RETRIES.len() - 1] {
            return Some((total, missing));
        }
    }
    None
}

fn apply(event: &str, data: &str) {
    let Ok(mut data) = serde_json::from_str::<Value>(data) else {
        return log(&format!("stores: {event} is not JSON, skipped"));
    };
    let ready = (event == READY).then(|| {
        let guilds = data["guilds"].as_array().map_or(&[][..], Vec::as_slice);
        let (count, partial) = (
            guilds.len(),
            guilds.iter().filter(|guild| guild["data_mode"] == "partial").count(),
        );
        let cached = match partial {
            0 => Some((0, 0)),
            _ => fill_from_cache(&mut data),
        };
        (count, partial, cached)
    });
    let now = Now::current();
    let applied = std::panic::catch_unwind(|| {
        if let Ok(mut state) = STATE.write() {
            state.apply(event, data, now);
        }
    });
    if applied.is_err() {
        log(&format!(
            "stores: applying {event} panicked, the mirror may be off until the next READY"
        ));
    }
    match ready {
        Some((guilds, partial, Some((filled, 0)))) => log(&format!(
            "stores: READY mirrored, {guilds} guilds, {filled} of {partial} partial ones filled from Phoenix's cache"
        )),
        Some((guilds, partial, Some((filled, missing)))) => log(&format!(
            "stores: READY mirrored, {guilds} guilds, {filled} of {partial} partial ones filled from Phoenix's cache, {missing} not in it and incomplete"
        )),
        Some((guilds, partial, None)) => log(&format!(
            "stores: READY mirrored, {guilds} guilds, Phoenix's cache could not be read so {partial} partial ones are incomplete"
        )),
        None => {}
    }
}

fn applied() {
    if let Ok(mut progress) = PROGRESS.lock() {
        progress.1 += 1;
    }
    APPLIED.notify_all();
}

pub fn install() -> String {
    let (sender, events) = channel::<(&'static str, String)>();
    let spawned = std::thread::Builder::new()
        .name("equicord-stores".to_owned())
        .spawn(move || {
            for (event, data) in events {
                apply(event, &data);
                applied();
            }
        });
    if let Err(err) = spawned {
        return format!("stores: the worker could not start: {err}");
    }
    if let Ok(mut queue) = QUEUE.lock() {
        *queue = Some(sender);
    }
    let owner = gateway::Owner::new();
    for event in EVENTS {
        gateway::after(owner, event, move |_, data| {
            let Ok(queue) = QUEUE.lock() else {
                return;
            };
            if let Ok(mut progress) = PROGRESS.lock() {
                progress.0 += 1;
            }
            if queue
                .as_ref()
                .is_none_or(|queue| queue.send((event, data.to_owned())).is_err())
            {
                applied();
            }
        });
    }
    format!("stores: mirroring {} gateway events", EVENTS.len())
}

fn caught_up() {
    let deadline = Instant::now() + CATCH_UP;
    let Ok(mut progress) = PROGRESS.lock() else {
        return;
    };
    let wanted = progress.0;
    while progress.1 < wanted {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        progress = match APPLIED.wait_timeout(progress, left) {
            Ok((progress, _)) => progress,
            Err(_) => return,
        };
    }
}

fn id<M>(args: &[Value], at: usize) -> Result<Id<M>, String> {
    let text = args
        .get(at)
        .and_then(Value::as_str)
        .ok_or(format!("argument {} must be an id", at + 1))?;
    text.parse().map_err(|err| format!("argument {}: {err}", at + 1))
}

fn optional<M>(args: &[Value], at: usize) -> Result<Option<Id<M>>, String> {
    match args.get(at) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => id(args, at).map(Some),
    }
}

#[cfg(windows)]
fn phoenix_user(id: UserId) -> Option<Value> {
    crate::api::users::get(id).map(|user| {
        serde_json::json!({
            "id": user["id"],
            "username": user["username"],
            "global_name": user["globalName"],
            "avatar": user["avatar"],
        })
    })
}

#[cfg(not(windows))]
fn phoenix_user(_: UserId) -> Option<Value> {
    None
}

pub fn user(id: UserId) -> Option<Value> {
    caught_up();
    STATE.read().ok()?.user(id)
}

pub fn query(method: &str, args: &[Value]) -> Result<Value, String> {
    caught_up();
    let now = Now::current();
    let state = STATE.read().map_err(|_| "the state mirror is unavailable".to_owned())?;
    let one = |value: Option<Value>| value.unwrap_or(Value::Null);
    let text = |id: Option<String>| id.map_or(Value::Null, Value::from);
    let in_channel = |channel: ChannelId, user: Option<UserId>| {
        state.permissions(state.channel_guild(channel)?, Some(channel), user, now)
    };
    Ok(match method {
        "currentUser" => one(state.current_user()),
        "user" => {
            let user = id(args, 0)?;
            one(state.user(user).or_else(|| phoenix_user(user)))
        }
        "guild" => one(state.guild(id(args, 0)?)),
        "guilds" => Value::from(state.guilds()),
        "channel" => one(state.channel(id(args, 0)?)),
        "channels" => Value::from(state.guild_channels(id(args, 0)?)),
        "privateChannels" => Value::from(state.private_channels()),
        "dmChannelId" => text(state.dm_channel(id(args, 0)?).map(|id| id.to_string())),
        "member" => one(state.member(id(args, 0)?, id(args, 1)?)),
        "members" => Value::from(state.members(id(args, 0)?)),
        "role" => one(state.role(id(args, 0)?, id(args, 1)?)),
        "roles" => Value::from(state.roles(id(args, 0)?)),
        "relationship" => one(state.relationship(id(args, 0)?)),
        "relationships" => Value::from(state.relationships()),
        "isFriend" => Value::from(state.relationship_is(id(args, 0)?, RelationshipType::Friend)),
        "isBlocked" => Value::from(state.relationship_is(id(args, 0)?, RelationshipType::Blocked)),
        "presence" => one(state.presence(id(args, 0)?)),
        "voiceState" => one(state.voice_state(id(args, 0)?)),
        "voiceStates" => Value::from(state.voice_states("channel_id", id::<ChannelMarker>(args, 0)?.get())),
        "guildVoiceStates" => Value::from(state.voice_states("guild_id", id::<GuildMarker>(args, 0)?.get())),
        "messages" => Value::from(state.messages(id(args, 0)?)),
        "message" => one(state.message(id(args, 0)?, id::<MessageMarker>(args, 1)?)),
        "typingUsers" => state
            .typing_users(id(args, 0)?, now)
            .into_iter()
            .map(|user| Value::from(user.to_string()))
            .collect(),
        "guildSettings" => one(state.guild_settings(optional(args, 0)?)),
        "isGuildMuted" => Value::from(state.guild_muted(optional(args, 0)?, now)),
        "isChannelMuted" => Value::from(state.channel_muted(id(args, 0)?, now)),
        "isMuted" => Value::from(state.muted(id(args, 0)?, now)),
        "readState" => one(state.read_state(id(args, 0)?)),
        "hasUnread" => Value::from(state.has_unread(id(args, 0)?)),
        "permissions" => text(in_channel(id(args, 0)?, optional(args, 1)?).map(|bits| bits.to_string())),
        "guildPermissions" => text(
            state
                .permissions(id(args, 0)?, None, optional(args, 1)?, now)
                .map(|bits| bits.to_string()),
        ),
        "can" => {
            let name = args.first().and_then(Value::as_str).unwrap_or_default();
            let wanted = Permissions::named(name)
                .or_else(|| name.parse().ok().map(Permissions::from_bits_retain))
                .ok_or(format!("unknown permission {name}"))?;
            Value::from(in_channel(id(args, 1)?, optional(args, 2)?).is_some_and(|bits| bits.contains(wanted)))
        }
        other => return Err(format!("stores has no method {other}")),
    })
}

#[cfg(test)]
pub fn apply_now(event: &str, data: Value) {
    if let Ok(mut state) = STATE.write() {
        state.apply(event, data, Now::current());
    }
}

#[cfg(test)]
mod tests;
