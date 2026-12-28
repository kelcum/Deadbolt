// Shared live Discord client state populated once in Rust from inbound Gateway events,
// mirroring original Equicord's core stores (UserStore, GuildStore, ChannelStore,
// RelationshipStore, VoiceStateStore, PresenceStore, MessageStore) without every plugin
// re-parsing multi-megabyte READY payloads in JS.
//
// Entries are stored as compact serialized JSON (`Box<str>`) with strict cardinality caps
// rather than `serde_json::Value` BTreeMap trees (~8-12x lower memory footprint on large
// signed-in accounts, and zero re-serialization overhead on JS store queries).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::read_states::ReadStates;

const MAX_USERS: usize = 4096;
const MAX_PRESENCES: usize = 2048;
const MAX_CHANNELS_TRACKED: usize = 128;
const MAX_MESSAGES_PER_CHANNEL: usize = 100;
const MAX_PHOENIX_MESSAGES: usize = 256;
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
const MAX_HISTORY_MESSAGES: usize = 256;
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
const HISTORY_READ_INTERVAL: Duration = Duration::from_secs(4);
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
const MAX_HISTORY_REQUESTS: usize = 128;
const MAX_GUILD_MEMBERS: usize = 200;
const MAX_MESSAGE_OVERRIDES: usize = 4096;
const MAX_HYDRATED_CHANNELS: usize = 2048;
#[cfg(not(test))]
const MAX_HYDRATED_GUILDS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSegment {
    pub kind: String, // "unchanged" | "added" | "removed"
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditHistoryLine {
    pub segments: Vec<DiffSegment>,
    pub suffix: String, // e.g. "(edited)"
}

#[derive(Clone, Debug, Default)]
pub struct MessageRowOverride {
    pub hidden: bool,
    manually_hidden: bool,
    keyword_hidden: bool,
    pub keyword_collapsed: bool,
    pub keyword_expanded: bool,
    blocked_hidden: bool,
    local_hidden: bool,
    pub hide_media: bool,
    pub media_removed: bool,
    pub content: Option<String>,
    pub embed_title: Option<String>,
    pub embed_description: Option<String>,
    pub embed_url: Option<String>,
    pub deleted: bool,
    pub delete_style: String,
    pub highlight_hidden: bool,
    pub collapsed: bool,
    pub collapsed_expanded: bool,
    pub edit_lines: Vec<EditHistoryLine>,
    pub has_history: bool,
    pub diff_disabled: bool,
    pub show_edit_diffs: bool,
    historical_fields: Arc<Map<String, Value>>,
}

impl MessageRowOverride {
    fn is_empty(&self) -> bool {
        !self.hidden
            && !self.keyword_collapsed
            && !self.hide_media
            && !self.media_removed
            && self.content.is_none()
            && self.embed_title.is_none()
            && self.embed_description.is_none()
            && self.embed_url.is_none()
            && !self.deleted
            && !self.highlight_hidden
            && !self.collapsed
            && !self.collapsed_expanded
            && !self.has_history
            && !self.diff_disabled
            && !self.show_edit_diffs
            && self.edit_lines.is_empty()
            && self.historical_fields.is_empty()
    }
}

#[derive(Default)]
struct OverrideCache {
    map: HashMap<u64, MessageRowOverride>,
    order: VecDeque<u64>,
}

impl OverrideCache {
    fn remove(&mut self, id: u64) {
        self.map.remove(&id);
        self.order.retain(|&existing| existing != id);
    }
}

static MESSAGE_OVERRIDES: RwLock<Option<OverrideCache>> = RwLock::new(None);
static HYDRATED_CHANNELS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
static PENDING_HYDRATE: AtomicU64 = AtomicU64::new(0);
static HYDRATE_FAILURE_LOGGED: OnceLock<()> = OnceLock::new();
#[cfg(not(test))]
static HYDRATED_GUILDS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
const HYDRATE_TTL: Duration = Duration::from_secs(60);

struct ClientState {
    me: Option<Box<str>>,
    me_id: Option<String>,
    ready_accounts: Vec<u64>,
    server_trace: Vec<String>,
    status: String,
    self_activities: Box<str>,
    users: HashMap<String, Box<str>>,
    user_order: VecDeque<String>,
    guilds: HashMap<String, Box<str>>,
    guild_settings: HashMap<String, Box<str>>,
    guild_owners: HashMap<u64, u64>,
    channels: HashMap<String, (Option<String>, Box<str>)>,
    read_states: ReadStates,
    relationships: HashMap<String, (Option<u64>, Box<str>)>,
    voice_states: HashMap<String, (String, Box<str>)>,
    presences: HashMap<String, Box<str>>,
    presence_order: VecDeque<String>,
    messages: HashMap<String, VecDeque<CachedMessage>>,
    message_channel_order: VecDeque<String>,
    history: VecDeque<(String, CachedMessage)>,
    history_read: Option<HistoryRead>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    history_read_started: Option<Instant>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    history_queue: VecDeque<(u64, u64)>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    history_worker: Option<Instant>,
}

struct HistoryRead {
    channel: String,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    started: Instant,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    message: u64,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    changed: HashMap<String, Option<Map<String, Value>>>,
    stale: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CachedMessage {
    id: String,
    author_id: Option<Box<str>>,
    json: Box<str>,
}

impl CachedMessage {
    fn new(id: &str, msg: &Value) -> Self {
        let mut cached = Self {
            id: id.to_owned(),
            author_id: None,
            json: Box::default(),
        };
        cached.set(msg);
        cached
    }

    fn set(&mut self, msg: &Value) {
        self.author_id = msg["author"]["id"].as_str().map(Box::from);
        self.json = compact(msg);
    }
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            me: None,
            me_id: None,
            ready_accounts: Vec::new(),
            server_trace: Vec::new(),
            status: "online".to_owned(),
            self_activities: "[]".into(),
            users: HashMap::new(),
            user_order: VecDeque::new(),
            guilds: HashMap::new(),
            guild_settings: HashMap::new(),
            guild_owners: HashMap::new(),
            channels: HashMap::new(),
            read_states: ReadStates::default(),
            relationships: HashMap::new(),
            voice_states: HashMap::new(),
            presences: HashMap::new(),
            presence_order: VecDeque::new(),
            messages: HashMap::new(),
            message_channel_order: VecDeque::new(),
            history: VecDeque::new(),
            history_read: None,
            #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
            history_read_started: None,
            #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
            history_queue: VecDeque::new(),
            #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
            history_worker: None,
        }
    }
}

impl ClientState {
    fn message(&self, channel: &str, id: &str) -> Option<&CachedMessage> {
        self.messages
            .get(channel)
            .and_then(|messages| messages.iter().find(|message| message.id == id))
            .or_else(|| {
                self.history
                    .iter()
                    .find_map(|(ch, message)| (ch == channel && message.id == id).then_some(message))
            })
    }

    fn message_mut(&mut self, channel: &str, id: &str) -> Option<&mut CachedMessage> {
        self.messages
            .get_mut(channel)
            .and_then(|messages| messages.iter_mut().find(|message| message.id == id))
            .or_else(|| {
                self.history
                    .iter_mut()
                    .find_map(|(ch, message)| (ch == channel && message.id == id).then_some(message))
            })
    }

    fn remove_channel_messages(&mut self, channel: &str) {
        self.messages.remove(channel);
        self.message_channel_order.retain(|id| id != channel);
        self.history.retain(|(id, _)| id != channel);
        #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
        if let Ok(channel) = channel.parse::<u64>() {
            self.history_queue.retain(|&(id, _)| id != channel);
        }
        self.supersede_history_read(channel);
    }

    fn update_history_read(&mut self, channel: &str, message: &str, fields: Option<&Map<String, Value>>) {
        #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
        {
            if fields.is_none()
                && let (Ok(channel), Ok(message)) = (channel.parse::<u64>(), message.parse::<u64>())
            {
                self.history_queue.retain(|&row| row != (channel, message));
            }
            let Some(read) = self
                .history_read
                .as_mut()
                .filter(|read| read.channel == channel && !read.stale)
            else {
                return;
            };
            if read.changed.len() == MAX_HISTORY_REQUESTS && !read.changed.contains_key(message) {
                read.stale = true;
                return;
            }
            if let Some(fields) = fields {
                if let Some(current) = read
                    .changed
                    .entry(message.to_owned())
                    .or_insert_with(|| Some(Map::new()))
                {
                    current.extend(
                        fields
                            .iter()
                            .filter(|(key, _)| crate::api::gateway::is_message_patch_field(key))
                            .map(|(key, value)| (key.clone(), value.clone())),
                    );
                }
            } else {
                read.changed.insert(message.to_owned(), None);
            }
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux", test)))]
        let _ = (channel, message, fields);
    }

    fn supersede_history_read(&mut self, channel: &str) {
        if let Some(read) = self.history_read.as_mut().filter(|read| read.channel == channel) {
            read.stale = true;
        }
    }
}

static STATE: RwLock<Option<ClientState>> = RwLock::new(None);
static PARKED: Mutex<Option<HashMap<usize, ClientState>>> = Mutex::new(None);

fn with_state_mut(f: impl FnOnce(&mut ClientState)) {
    if let Ok(mut guard) = STATE.write() {
        let state = guard.get_or_insert_with(ClientState::default);
        f(state);
    }
}

fn with_state<R>(f: impl FnOnce(&ClientState) -> R) -> Option<R> {
    let guard = STATE.read().ok()?;
    guard.as_ref().map(f)
}

fn compact(value: &Value) -> Box<str> {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".to_owned())
        .into_boxed_str()
}

fn join_json_array<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::from("[");
    let mut first = true;
    for item in items {
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(item);
    }
    out.push(']');
    out
}

pub fn interested(event: &str) -> bool {
    matches!(
        event,
        "READY"
            | "READY_SUPPLEMENTAL"
            | "USER_UPDATE"
            | "USER_SETTINGS_UPDATE"
            | "USER_GUILD_SETTINGS_UPDATE"
            | "USER_SETTINGS_PROTO_UPDATE"
            | "SESSIONS_REPLACE"
            | "GUILD_CREATE"
            | "GUILD_UPDATE"
            | "GUILD_DELETE"
            | "GUILD_EMOJIS_UPDATE"
            | "GUILD_ROLE_CREATE"
            | "GUILD_ROLE_UPDATE"
            | "GUILD_ROLE_DELETE"
            | "GUILD_MEMBERS_CHUNK"
            | "GUILD_MEMBER_UPDATE"
            | "CHANNEL_CREATE"
            | "CHANNEL_UPDATE"
            | "CHANNEL_DELETE"
            | "CHANNEL_UNREAD_UPDATE"
            | "PASSIVE_UPDATE_V1"
            | "PASSIVE_UPDATE_V2"
            | "THREAD_CREATE"
            | "THREAD_UPDATE"
            | "THREAD_DELETE"
            | "THREAD_LIST_SYNC"
            | "THREAD_MEMBER_UPDATE"
            | "THREAD_MEMBERS_UPDATE"
            | "RELATIONSHIP_ADD"
            | "RELATIONSHIP_UPDATE"
            | "RELATIONSHIP_REMOVE"
            | "VOICE_STATE_UPDATE"
            | "PRESENCE_UPDATE"
            | "GUILD_MEMBER_LIST_UPDATE"
            | "MESSAGE_CREATE"
            | "MESSAGE_REACTION_ADD"
            | "MESSAGE_REACTION_REMOVE"
            | "MESSAGE_REACTION_REMOVE_ALL"
            | "MESSAGE_REACTION_REMOVE_EMOJI"
            | "MESSAGE_ACK"
            | "MESSAGE_UPDATE"
            | "MESSAGE_DELETE"
            | "MESSAGE_DELETE_BULK"
    )
}

#[cfg(test)]
pub fn reset() {
    if let Ok(mut guard) = STATE.write() {
        *guard = None;
    }
    if let Ok(mut guard) = MESSAGE_OVERRIDES.write() {
        *guard = None;
    }
    *PARKED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    PENDING_HYDRATE.store(0, Ordering::Relaxed);
    crate::plugin_api::user_settings::reset();
    crate::plugin_api::frecency::reset();
    crate::plugin_api::composer::clear_account();
}

fn record_user(state: &mut ClientState, user: &Value) {
    let Some(id) = user.get("id").and_then(Value::as_str) else {
        return;
    };
    let encoded = match state
        .users
        .get(id)
        .filter(|_| user.get("username").is_none())
        .and_then(|stored| serde_json::from_str::<Value>(stored).ok())
    {
        Some(mut stored) => {
            if let (Some(stored), Some(fields)) = (stored.as_object_mut(), user.as_object()) {
                stored.extend(fields.iter().map(|(key, value)| (key.clone(), value.clone())));
            }
            compact(&stored)
        }
        None => compact(user),
    };
    if !state.users.contains_key(id) {
        if state.users.len() >= MAX_USERS {
            while let Some(oldest) = state.user_order.pop_front() {
                if state.me_id.as_deref() == Some(oldest.as_str()) {
                    continue;
                }
                if state.users.remove(&oldest).is_some() {
                    break;
                }
            }
        }
        state.user_order.push_back(id.to_owned());
    }
    state.users.insert(id.to_owned(), encoded);
}

fn record_channel(state: &mut ClientState, ch: &Value, guild_id: Option<&str>) {
    let Some(id) = ch.get("id").and_then(Value::as_str) else {
        return;
    };
    let resolved_guild = guild_id.or_else(|| ch.get("guild_id").and_then(Value::as_str));
    state.read_states.channel(ch, resolved_guild);
    let mut entry = json!({
        "id": id,
        "type": ch.get("type").and_then(Value::as_u64).unwrap_or(0),
        "name": ch.get("name").and_then(Value::as_str).unwrap_or(""),
        "topic": ch.get("topic").and_then(Value::as_str).unwrap_or(""),
        "rate_limit_per_user": ch.get("rate_limit_per_user").and_then(Value::as_u64).unwrap_or(0),
        "last_message_id": ch.get("last_message_id").cloned().unwrap_or(Value::Null),
        "parent_id": ch.get("parent_id").cloned().unwrap_or(Value::Null),
        "user_limit": ch.get("user_limit").and_then(Value::as_u64).unwrap_or(0),
        "nsfw": ch.get("nsfw").and_then(Value::as_bool).unwrap_or(false),
        "thread_metadata": ch.get("thread_metadata"),
        "permission_overwrites": ch.get("permission_overwrites").cloned().unwrap_or_else(|| json!([])),
    });
    if let Some(gid) = resolved_guild {
        entry["guild_id"] = Value::String(gid.to_owned());
    }
    let existing_ch: Option<Value> = state
        .channels
        .get(id)
        .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok());
    if ch.get("last_message_id").is_none()
        && let Some(prev) = &existing_ch
    {
        entry["last_message_id"] = prev["last_message_id"].clone();
    }
    if let Some(icon) = ch.get("icon").or_else(|| existing_ch.as_ref()?.get("icon"))
        && icon.is_string()
    {
        entry["icon"] = icon.clone();
    }
    if let Some(recipients) = ch.get("recipients").and_then(Value::as_array) {
        let mut ids = Vec::with_capacity(recipients.len());
        for u in recipients {
            record_user(state, u);
            if let Some(uid) = u.get("id").and_then(Value::as_str) {
                ids.push(Value::String(uid.to_owned()));
            }
        }
        entry["recipient_ids"] = Value::Array(ids);
        entry["recipients"] = Value::Array(recipients.clone());
    } else if let Some(recipient_ids) = ch.get("recipient_ids").and_then(Value::as_array) {
        entry["recipient_ids"] = Value::Array(recipient_ids.clone());
    } else if let Some(prev) = existing_ch.as_ref() {
        if let Some(prev_ids) = prev.get("recipient_ids") {
            entry["recipient_ids"] = prev_ids.clone();
        }
        if let Some(prev_recips) = prev.get("recipients") {
            entry["recipients"] = prev_recips.clone();
        }
    }
    state
        .channels
        .insert(id.to_owned(), (resolved_guild.map(str::to_owned), compact(&entry)));
}

fn restore_guild(state: &mut ClientState, cache: &crate::sqlite::Db, gid: &str) {
    let Ok(id) = gid.parse::<u64>() else { return };
    let key = format!("{id:020}");
    let read = |sql, args: &[&[u8]]| -> Vec<Value> {
        cache
            .texts(sql, args)
            .into_iter()
            .flatten()
            .filter_map(|text| serde_json::from_str(&text).ok())
            .collect()
    };
    let Some(Value::Object(mut guild)) = read(c"SELECT v FROM guilds WHERE k=?1", &[key.as_bytes()]).pop() else {
        return;
    };
    guild.insert("id".to_owned(), json!(gid));
    for (name, sql) in [
        ("emojis", c"SELECT v FROM guild_emojis WHERE k=?1"),
        ("stickers", c"SELECT v FROM guild_stickers WHERE k=?1"),
    ] {
        if let Some(list) = read(sql, &[key.as_bytes()]).pop() {
            guild.insert(name.to_owned(), list);
        }
    }
    let channels = read(
        c"SELECT json_set(CAST(c.v AS TEXT),'$.topic',json_extract(CAST(t.v AS TEXT),'$'))
        FROM channels c LEFT JOIN channel_topics t ON t.k=c.k WHERE c.k>?1 AND c.k<?2",
        &[format!("{key}:").as_bytes(), format!("{key};").as_bytes()],
    );
    guild.insert("channels".to_owned(), Value::Array(channels));
    let me = state.me_id.as_deref().and_then(|me| {
        let user: u64 = me.parse().ok()?;
        let mut member = read(
            c"SELECT v FROM members WHERE k=?1",
            &[format!("{key}:{user:020}").as_bytes()],
        )
        .pop()?;
        member.as_object_mut()?.insert("user".to_owned(), json!({ "id": me }));
        Some(member)
    });
    record_guild(state, &Value::Object(guild), me);
}

fn merge_partial(existing: Option<&Value>, changed: &[Value], deleted: &Value) -> Value {
    let gone = |entry: &Value| {
        changed.iter().any(|new| new["id"] == entry["id"])
            || deleted.as_array().is_some_and(|ids| ids.contains(&entry["id"]))
    };
    let kept = existing
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| !gone(entry));
    Value::Array(kept.chain(changed).cloned().collect())
}

fn record_guild(state: &mut ClientState, guild: &Value, self_member: Option<Value>) {
    let Some(gid) = guild.get("id").and_then(Value::as_str) else {
        return;
    };
    let existing: Option<Value> = state
        .guilds
        .get(gid)
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    let is_partial = guild.get("data_mode").and_then(Value::as_str) == Some("partial");
    let partial = guild.get("partial_updates");

    let has_channels = guild.get("channels").and_then(Value::as_array).is_some();
    let mut channel_ids: Vec<Value> = if is_partial || !has_channels {
        existing
            .as_ref()
            .and_then(|e| e.get("channel_ids").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if !has_channels {
        for (cid, (ch_gid, _)) in &state.channels {
            if ch_gid.as_deref() == Some(gid) && !channel_ids.iter().any(|v| v.as_str() == Some(cid.as_str())) {
                channel_ids.push(Value::String(cid.clone()));
            }
        }
    }
    let mut push_channel = |ch: &Value| {
        if let Some(cid) = ch.get("id").and_then(Value::as_str)
            && !channel_ids.iter().any(|v| v.as_str() == Some(cid))
        {
            channel_ids.push(Value::String(cid.to_owned()));
        }
        record_channel(state, ch, Some(gid));
    };
    if let Some(channels) = guild.get("channels").and_then(Value::as_array) {
        for ch in channels {
            push_channel(ch);
        }
    }
    if let Some(channels) = partial.and_then(|p| p.get("channels")).and_then(Value::as_array) {
        for ch in channels {
            push_channel(ch);
        }
    }
    if let Some(threads) = guild.get("threads").and_then(Value::as_array) {
        for th in threads {
            push_channel(th);
        }
        for th in threads {
            state.read_states.joined_thread(&th["id"], true);
        }
    }
    state.read_states.channel_updates(gid, &guild["channel_updates"]);
    for id in guild["partial_updates"]["deleted_channel_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        state.read_states.remove(id);
        state.channels.remove(id);
        channel_ids.retain(|channel| channel.as_str() != Some(id));
    }
    if let Some(members) = guild.get("members").and_then(Value::as_array) {
        for m in members.iter().take(MAX_GUILD_MEMBERS) {
            if let Some(u) = m.get("user") {
                record_user(state, u);
            }
        }
    }
    if let Some(states) = guild.get("voice_states").and_then(Value::as_array) {
        for vs in states {
            let member = guild["members"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|member| vs["user_id"].is_string() && member["user"]["id"] == vs["user_id"])
                .filter(|_| vs["member"].is_null());
            let mut vs = vs.clone();
            if let Some(member) = member {
                vs["member"] = member.clone();
            }
            record_voice_state(state, &vs, Some(gid));
        }
    }
    if let Some(presences) = guild.get("presences").and_then(Value::as_array) {
        for p in presences {
            record_presence(state, p);
        }
    }
    let props = guild.get("properties");
    let field = |key: &str| {
        guild
            .get(key)
            .or_else(|| props.and_then(|p| p.get(key)))
            .or_else(|| existing.as_ref().and_then(|e| e.get(key)))
    };
    let array_field = |key: &str| -> Value {
        if let Some(arr) = guild.get(key).and_then(Value::as_array)
            && (!arr.is_empty() || !is_partial)
        {
            return Value::Array(arr.clone());
        }
        if let Some(updates) = partial {
            let changed = updates[key].as_array().map_or(&[][..], Vec::as_slice);
            let deleted = &updates[format!("deleted_{}_ids", key.trim_end_matches('s'))];
            return merge_partial(existing.as_ref().and_then(|e| e.get(key)), changed, deleted);
        }
        existing
            .as_ref()
            .and_then(|e| e.get(key).cloned())
            .unwrap_or_else(|| json!([]))
    };
    let mut members: Vec<Value> = match guild.get("members").and_then(Value::as_array) {
        Some(arr) if !arr.is_empty() => arr.iter().take(MAX_GUILD_MEMBERS).cloned().collect(),
        _ => existing
            .as_ref()
            .and_then(|e| e.get("members").and_then(Value::as_array).cloned())
            .unwrap_or_default(),
    };
    if let Some(me) = self_member {
        put_self_member(&mut members, me);
    }
    let summary = json!({
        "id": gid,
        "name": field("name").and_then(Value::as_str).unwrap_or_default(),
        "description": field("description"),
        "icon": field("icon").cloned().unwrap_or(Value::Null),
        "owner_id": field("owner_id").cloned().unwrap_or(Value::Null),
        "rules_channel_id": field("rules_channel_id"),
        "features": field("features").cloned().unwrap_or_else(|| json!([])),
        "roles": array_field("roles"),
        "emojis": array_field("emojis"),
        "stickers": array_field("stickers"),
        "members": members,
        "member_count": guild.get("member_count").or_else(|| existing.as_ref().and_then(|e| e.get("member_count"))).cloned().unwrap_or(Value::Null),
        "channel_ids": channel_ids,
    });
    if let (Ok(id), Some(owner)) = (gid.parse(), summary["owner_id"].as_str().and_then(|o| o.parse().ok())) {
        state.guild_owners.insert(id, owner);
    }
    state.guilds.insert(gid.to_owned(), compact(&summary));
}

fn member_user_id(member: &Value) -> Option<&str> {
    member
        .get("user")
        .and_then(|u| u.get("id"))
        .or_else(|| member.get("user_id"))
        .and_then(Value::as_str)
}

fn put_self_member(members: &mut Vec<Value>, me: Value) {
    let me_id = member_user_id(&me).map(str::to_owned);
    members.retain(|m| member_user_id(m) != me_id.as_deref());
    members.insert(0, me);
    members.truncate(MAX_GUILD_MEMBERS);
}

fn ready_self_member(ready: &Value, guild_index: usize, me_id: &str) -> Option<Value> {
    let mut member = ready
        .get("merged_members")?
        .get(guild_index)?
        .as_array()?
        .iter()
        .find(|m| m.get("user_id").and_then(Value::as_str) == Some(me_id))?
        .clone();
    member
        .as_object_mut()?
        .insert("user".to_owned(), json!({ "id": me_id }));
    Some(member)
}

fn record_guild_settings(state: &mut ClientState, settings: &Value) {
    let id = match &settings["guild_id"] {
        Value::String(id) => id.as_str(),
        Value::Null if settings["channel_overrides"].is_array() => "@me",
        _ => return,
    };
    if let Some(previous) = state.guild_settings.get_mut(id)
        && let Ok(Value::Object(mut fields)) = serde_json::from_str(previous)
        && let Some(update) = settings.as_object()
    {
        fields.extend(update.clone());
        *previous = compact(&Value::Object(fields));
        return;
    }
    state.guild_settings.insert(id.to_owned(), compact(settings));
}

fn record_voice_state(state: &mut ClientState, vs: &Value, guild_id: Option<&str>) {
    let Some(uid) = vs.get("user_id").and_then(Value::as_str) else {
        return;
    };
    if let Some(u) = vs.get("member").and_then(|m| m.get("user")) {
        record_user(state, u);
    }
    let channel_id = vs.get("channel_id").and_then(Value::as_str);
    if let Some(cid) = channel_id {
        // A READY snapshot only establishes when we first observed the connection.
        let observed = state
            .voice_states
            .get(uid)
            .filter(|(channel, _)| channel == cid)
            .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
            .and_then(|old| old["observed_since"].as_u64())
            .unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            });
        let mut entry = json!({
            "observed_since": observed,
            "user_id": uid,
            "channel_id": cid,
            "self_mute": vs.get("self_mute").and_then(Value::as_bool).unwrap_or(false),
            "self_deaf": vs.get("self_deaf").and_then(Value::as_bool).unwrap_or(false),
            "mute": vs.get("mute").and_then(Value::as_bool).unwrap_or(false),
            "deaf": vs.get("deaf").and_then(Value::as_bool).unwrap_or(false),
            "self_video": vs.get("self_video").and_then(Value::as_bool).unwrap_or(false),
            "self_stream": vs.get("self_stream").and_then(Value::as_bool).unwrap_or(false),
        });
        let previous = state
            .voice_states
            .get(uid)
            .filter(|(channel, _)| channel == cid)
            .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok());
        if let Some(time) = vs["connected_at"]
            .as_u64()
            .or_else(|| previous.as_ref()?["connected_at"].as_u64())
        {
            entry["connected_at"] = time.into();
        }
        if let Some(gid) = guild_id.or_else(|| vs.get("guild_id").and_then(Value::as_str)) {
            entry["guild_id"] = Value::String(gid.to_owned());
            if let Some(nick) = vs["member"]["nick"].as_str() {
                entry["member"] = json!({ "nick": nick });
            }
            if let Some(roles) = vs["member"]["roles"]
                .as_array()
                .or_else(|| previous.as_ref()?["member"]["roles"].as_array())
            {
                entry["member"]["roles"] = Value::Array(roles.clone());
            }
            let member = Some(&vs["member"])
                .filter(|member| member.is_object())
                .or_else(|| previous.as_ref()?.get("member"));
            if let Some(avatar) = member.and_then(|member| member["avatar"].as_str()) {
                entry["member"]["avatar"] = avatar.into();
            }
            if vs["suppress"] == true {
                entry["suppress"] = true.into();
            }
        }
        state
            .voice_states
            .insert(uid.to_owned(), (cid.to_owned(), compact(&entry)));
    } else {
        state.voice_states.remove(uid);
    }
}

fn advance_last_message(state: &mut ClientState, channel: &Value, message: &Value) {
    let (Some(channel), Some(message)) = (channel.as_str(), message.as_str()) else {
        return;
    };
    let number = |id: &str| id.parse::<u64>().unwrap_or(0);
    if let Some((_, stored)) = state.channels.get_mut(channel)
        && let Ok(mut entry) = serde_json::from_str::<Value>(stored)
        && number(entry["last_message_id"].as_str().unwrap_or("0")) < number(message)
    {
        entry["last_message_id"] = json!(message);
        *stored = compact(&entry);
    }
}

fn record_presence(state: &mut ClientState, p: &Value) {
    let Some(uid) = p
        .get("user")
        .and_then(|u| u.get("id"))
        .and_then(Value::as_str)
        .or_else(|| p.get("user_id").and_then(Value::as_str))
    else {
        return;
    };
    if let Some(fields) = p["user"].as_object().filter(|user| user.contains_key("username"))
        && let Some(mut user) = state
            .users
            .get(uid)
            .and_then(|user| serde_json::from_str::<Value>(user).ok())
        && let Some(stored) = user.as_object_mut()
    {
        stored.extend(fields.iter().map(|(key, value)| (key.clone(), value.clone())));
        record_user(state, &user);
    }
    let entry = json!({
        "user_id": uid,
        "status": p.get("status").and_then(Value::as_str).unwrap_or("offline"),
        "client_status": p.get("client_status").cloned().unwrap_or_else(|| json!({})),
        "activities": p.get("activities").cloned().unwrap_or_else(|| json!([])),
    });
    if state.me_id.as_deref() == Some(uid) {
        if let Some(status) = p.get("status").and_then(Value::as_str) {
            state.status = status.to_owned();
        }
        if let Some(acts) = p.get("activities")
            && acts.is_array()
        {
            state.self_activities = compact(acts);
        }
    }
    if !state.presences.contains_key(uid) {
        if state.presences.len() >= MAX_PRESENCES {
            let friend = |id: &String| state.relationships.get(id).is_some_and(|(kind, _)| *kind == Some(1));
            let at = state.presence_order.iter().position(|id| !friend(id)).unwrap_or(0);
            if let Some(oldest) = state.presence_order.remove(at) {
                state.presences.remove(&oldest);
            }
        }
        state.presence_order.push_back(uid.to_owned());
    }
    state.presences.insert(uid.to_owned(), compact(&entry));
}

fn record_message(state: &mut ClientState, msg: &Value) {
    let (Some(ch), Some(id)) = (
        msg.get("channel_id").and_then(Value::as_str),
        msg.get("id").and_then(Value::as_str),
    ) else {
        return;
    };
    if let Some(author) = msg.get("author") {
        record_user(state, author);
    }
    if !state.messages.contains_key(ch) {
        if state.message_channel_order.len() >= MAX_CHANNELS_TRACKED
            && let Some(oldest) = state.message_channel_order.pop_front()
        {
            state.messages.remove(&oldest);
        }
        state.message_channel_order.push_back(ch.to_owned());
    }
    state
        .history
        .retain(|(channel, message)| channel != ch || message.id != id);
    let list = state.messages.entry(ch.to_owned()).or_default();
    if let Some(existing) = list.iter_mut().find(|m| m.id == id) {
        existing.set(msg);
    } else {
        if list.len() >= MAX_MESSAGES_PER_CHANNEL {
            list.pop_front();
        }
        list.push_back(CachedMessage::new(id, msg));
    }
    if crate::plugin_api::message_accessories::invalidate(ch, id) {
        crate::plugin_api::message_decorations::request_redraw();
    }
}

fn apply_reaction(event: &str, data: &Value, message: &mut Value, own: bool) -> bool {
    if data["optimistic"] == true {
        return false;
    }
    if event == "MESSAGE_REACTION_REMOVE_ALL" {
        if !message["reactions"].as_array().is_some_and(|rows| !rows.is_empty()) {
            return false;
        }
        message["reactions"] = json!([]);
        return true;
    }
    let emoji = &data["emoji"];
    if !emoji["id"].is_string() && !emoji["name"].is_string() {
        return false;
    }
    let add = event == "MESSAGE_REACTION_ADD";
    if add && message["reactions"].is_null() {
        message["reactions"] = json!([]);
    }
    let Some(rows) = message["reactions"].as_array_mut() else {
        return false;
    };
    let index = rows.iter().position(|row| {
        let other = &row["emoji"];
        other["id"] == emoji["id"] && (!emoji["id"].is_null() || other["name"] == emoji["name"])
    });
    if event == "MESSAGE_REACTION_REMOVE_EMOJI" {
        let Some(index) = index else { return false };
        rows.remove(index);
        return true;
    }
    let index = if let Some(index) = index {
        index
    } else if add {
        rows.push(json!({ "emoji": emoji, "count": 0 }));
        rows.len() - 1
    } else {
        return false;
    };
    let row = &mut rows[index];
    let burst = data["burst"] == true || data["type"] == 1;
    let flag = if burst { "me_burst" } else { "me" };
    if own && row[flag].as_bool() == Some(add) {
        return false;
    }
    let count = row["count"].as_u64().unwrap_or_default();
    let mut special = row["count_details"]["burst"].as_u64().unwrap_or_default();
    let mut normal = row["count_details"]["normal"]
        .as_u64()
        .unwrap_or_else(|| count.saturating_sub(special));
    let selected = if burst { &mut special } else { &mut normal };
    if !add && *selected == 0 {
        return false;
    }
    *selected = if add { selected.saturating_add(1) } else { *selected - 1 };
    let total = normal.saturating_add(special);
    if total == 0 {
        rows.remove(index);
        return true;
    }
    row["count"] = json!(total);
    row["count_details"] = json!({ "normal": normal, "burst": special });
    if own {
        row[flag] = json!(add);
    }
    true
}

/// Applies an inbound post-hook Gateway event payload to the shared Rust client state.
pub fn ingest(event: &str, data_json: &str) {
    if !interested(event) {
        return;
    }
    let Ok(data) = serde_json::from_str::<Value>(data_json) else {
        return;
    };
    crate::plugin_api::user_settings::ingest(event, &data);
    crate::plugin_api::frecency::ingest(event, &data);
    if event == "READY" {
        super::accounts::keep_ready(None, data_json);
    }
    if event == "READY"
        && let Some(map) = HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
    {
        map.clear();
    }
    with_state_mut(|state| apply(state, event, &data, true));
}

pub(crate) fn ingest_background(account: usize, event: &str, data_json: &str) {
    let Ok(data) = serde_json::from_str::<Value>(data_json) else {
        return;
    };
    crate::plugin_api::user_settings::ingest_account(Some(account), event, &data);
    if event == "READY" {
        super::accounts::keep_ready(Some(account), data_json);
    }
    if let Ok(mut parked) = PARKED.lock() {
        apply(
            parked.get_or_insert_default().entry(account).or_default(),
            event,
            &data,
            false,
        );
    }
}

pub(crate) fn switch_account(from: usize, to: usize) {
    crate::plugin_api::user_settings::switch_account(from, to);
    if let Ok(mut parked) = PARKED.lock() {
        let parked = parked.get_or_insert_default();
        with_state_mut(|state| {
            let next = parked.remove(&to).unwrap_or_default();
            parked.insert(from, std::mem::replace(state, next));
        });
    }
    crate::plugin_api::composer::clear_account();
    if let Some(map) = HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        map.clear();
    }
}

fn apply(state: &mut ClientState, event: &str, data: &Value, live: bool) {
    match event {
        "READY" => {
            let trace = &data["_trace"];
            let entries = trace.as_array().map_or(std::slice::from_ref(trace), Vec::as_slice);
            state.server_trace = entries
                .iter()
                .take(128)
                .filter_map(Value::as_str)
                .flat_map(str::lines)
                .filter(|line| !line.trim().is_empty())
                .take(128)
                .map(|line| line.chars().take(512).collect())
                .collect();
            state.read_states.ready(data);
            state.users.clear();
            state.user_order.clear();
            state.guilds.clear();
            state.guild_settings.clear();
            let settings = &data["user_guild_settings"];
            if let Some(entries) = settings.as_array().or_else(|| settings["entries"].as_array()) {
                for entry in entries {
                    record_guild_settings(state, entry);
                }
            }
            state.guild_owners.clear();
            state.channels.clear();
            state.relationships.clear();
            state.voice_states.clear();
            state.presences.clear();
            state.presence_order.clear();
            state.messages.clear();
            state.message_channel_order.clear();
            if let Some(user) = data.get("user") {
                if live && state.me_id.as_deref() != user.get("id").and_then(Value::as_str) {
                    crate::plugin_api::composer::clear_account();
                }
                state.me_id = user.get("id").and_then(Value::as_str).map(str::to_owned);
                if let Some(id) = state.me_id.as_deref().and_then(|id| id.parse().ok())
                    && !state.ready_accounts.contains(&id)
                {
                    state.ready_accounts.push(id);
                }
                state.me = Some(compact(user));
                record_user(state, user);
            }
            if let Some(sessions) = data.get("sessions").and_then(Value::as_array)
                && let Some(first) = sessions.first()
            {
                if let Some(s) = first.get("status").and_then(Value::as_str) {
                    state.status = s.to_owned();
                }
                if let Some(acts) = first.get("activities").filter(|v| v.is_array()) {
                    state.self_activities = compact(acts);
                }
            }
            if let Some(users) = data.get("users").and_then(Value::as_array) {
                for u in users {
                    record_user(state, u);
                }
            }
            if let Some(rels) = data.get("relationships").and_then(Value::as_array) {
                for r in rels {
                    if let Some(id) = r.get("id").and_then(Value::as_str) {
                        if let Some(u) = r.get("user") {
                            record_user(state, u);
                        }
                        let kind = r.get("type").and_then(Value::as_u64);
                        state.relationships.insert(id.to_owned(), (kind, compact(r)));
                    }
                }
            }
            if let Some(dms) = data.get("private_channels").and_then(Value::as_array) {
                for ch in dms {
                    record_channel(state, ch, None);
                }
            }
            if let Some(guilds) = data.get("guilds").and_then(Value::as_array) {
                let partial = |g: &Value| g["data_mode"] == "partial";
                let cache = guilds
                    .iter()
                    .any(partial)
                    .then(|| crate::sqlite::Db::cache(state.me_id.as_deref()?.parse().ok()?))
                    .flatten();
                for (index, g) in guilds.iter().enumerate() {
                    if let (Some(cache), Some(id)) = (cache.as_ref().filter(|_| partial(g)), g["id"].as_str()) {
                        restore_guild(state, cache, id);
                    }
                    let me = state
                        .me_id
                        .as_deref()
                        .and_then(|me_id| ready_self_member(data, index, me_id));
                    record_guild(state, g, me);
                }
            }
        }
        "READY_SUPPLEMENTAL" => {
            for channel in data["lazy_private_channels"].as_array().into_iter().flatten() {
                state.read_states.channel(channel, None);
            }
            if let Some(mp) = data.get("merged_presences") {
                if let Some(friends) = mp.get("friends").and_then(Value::as_array) {
                    for p in friends {
                        record_presence(state, p);
                    }
                }
                if let Some(guild_pres) = mp.get("guilds").and_then(Value::as_array) {
                    for list in guild_pres {
                        if let Some(arr) = list.as_array() {
                            for p in arr {
                                record_presence(state, p);
                            }
                        }
                    }
                }
            }
            if let Some(guilds) = data.get("guilds").and_then(Value::as_array) {
                for g in guilds {
                    let gid = g.get("id").and_then(Value::as_str);
                    if let Some(states) = g.get("voice_states").and_then(Value::as_array) {
                        for vs in states {
                            record_voice_state(state, vs, gid);
                        }
                    }
                }
            }
        }
        "GUILD_EMOJIS_UPDATE" => {
            if let Some(gid) = data["guild_id"].as_str()
                && data["emojis"].is_array()
                && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut guild) = serde_json::from_str::<Value>(raw)
            {
                guild["emojis"] = data["emojis"].clone();
                *raw = compact(&guild);
            }
        }
        "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
            if let (Some(gid), Some(role)) = (data.get("guild_id").and_then(Value::as_str), data.get("role"))
                && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(roles) = g.get_mut("roles").and_then(Value::as_array_mut)
            {
                let rid = role.get("id").and_then(Value::as_str);
                if let Some(existing) = roles.iter_mut().find(|r| r.get("id").and_then(Value::as_str) == rid) {
                    *existing = role.clone();
                } else {
                    roles.push(role.clone());
                }
                *raw = compact(&g);
            }
        }
        "GUILD_ROLE_DELETE" => {
            if let (Some(gid), Some(rid)) = (
                data.get("guild_id").and_then(Value::as_str),
                data.get("role_id").and_then(Value::as_str),
            ) && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(roles) = g.get_mut("roles").and_then(Value::as_array_mut)
            {
                roles.retain(|r| r.get("id").and_then(Value::as_str) != Some(rid));
                *raw = compact(&g);
            }
        }
        "GUILD_MEMBERS_CHUNK" => {
            if let Some(members) = data.get("members").and_then(Value::as_array) {
                for m in members {
                    if let Some(u) = m.get("user") {
                        record_user(state, u);
                    }
                }
                if let Some(gid) = data.get("guild_id").and_then(Value::as_str)
                    && let Some(raw) = state.guilds.get_mut(gid)
                    && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                    && let Some(existing) = g.get_mut("members").and_then(Value::as_array_mut)
                {
                    for m in members {
                        if existing.len() >= MAX_GUILD_MEMBERS {
                            break;
                        }
                        if let Some(uid) = member_user_id(m) {
                            if let Some(slot) = existing.iter_mut().find(|e| member_user_id(e) == Some(uid)) {
                                *slot = m.clone();
                            } else {
                                existing.push(m.clone());
                            }
                        }
                    }
                    *raw = compact(&g);
                }
            }
        }
        "GUILD_MEMBER_UPDATE" => {
            let uid = data.get("user").and_then(|u| u.get("id")).and_then(Value::as_str);
            if uid.is_some()
                && uid == state.me_id.as_deref()
                && let Some(gid) = data.get("guild_id").and_then(Value::as_str)
                && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(members) = g.get_mut("members").and_then(Value::as_array_mut)
            {
                let mut me = data.clone();
                if let Some(fields) = me.as_object_mut() {
                    fields.remove("guild_id");
                }
                put_self_member(members, me);
                *raw = compact(&g);
            }
        }
        "USER_UPDATE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                if live && state.me_id.as_deref() != Some(id) {
                    crate::plugin_api::composer::clear_account();
                }
                state.me_id = Some(id.to_owned());
            }
            state.me = Some(compact(data));
            record_user(state, data);
        }
        "SESSIONS_REPLACE" => {
            if let Some(first) = data.as_array().and_then(|arr| arr.first()) {
                if let Some(s) = first.get("status").and_then(Value::as_str) {
                    state.status = s.to_owned();
                }
                if let Some(acts) = first.get("activities").filter(|v| v.is_array()) {
                    state.self_activities = compact(acts);
                }
            }
        }
        "USER_GUILD_SETTINGS_UPDATE" => record_guild_settings(state, data),
        "GUILD_CREATE" | "GUILD_UPDATE" => record_guild(state, data, None),
        "GUILD_DELETE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.read_states.remove_guild(id);
                state.guilds.remove(id);
                if data["unavailable"] != true {
                    state.guild_settings.remove(id);
                }
                if let Ok(id) = id.parse() {
                    state.guild_owners.remove(&id);
                }
                let removed_channels: Vec<String> = state
                    .channels
                    .iter()
                    .filter(|(_, (gid, _))| gid.as_deref() == Some(id))
                    .map(|(cid, _)| cid.clone())
                    .collect();
                for cid in &removed_channels {
                    state.channels.remove(cid);
                    state.remove_channel_messages(cid);
                }
                state.voice_states.retain(|_, (cid, raw)| {
                    if removed_channels.iter().any(|c| c == cid) {
                        return false;
                    }
                    serde_json::from_str::<Value>(raw)
                        .ok()
                        .and_then(|v| v.get("guild_id").and_then(Value::as_str).map(|g| g != id))
                        .unwrap_or(true)
                });
            }
        }
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
            record_channel(state, data, None);
            if event == "THREAD_CREATE" {
                let own = state.me_id.is_some() && state.me_id.as_deref() == data["owner_id"].as_str();
                state.read_states.thread_created(data, own);
            }
            if let (Some(cid), Some(gid)) = (
                data.get("id").and_then(Value::as_str),
                data.get("guild_id").and_then(Value::as_str),
            ) && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(cids) = g.get_mut("channel_ids").and_then(Value::as_array_mut)
                && !cids.iter().any(|v| v.as_str() == Some(cid))
            {
                cids.push(Value::String(cid.to_owned()));
                *raw = compact(&g);
            }
        }
        "CHANNEL_DELETE" | "THREAD_DELETE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.read_states.remove(id);
                let cached_gid = state.channels.remove(id).and_then(|(gid, _)| gid);
                state.remove_channel_messages(id);
                let gid = data
                    .get("guild_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or(cached_gid);
                if let Some(gid) = gid
                    && let Some(raw) = state.guilds.get_mut(&gid)
                    && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                    && let Some(cids) = g.get_mut("channel_ids").and_then(Value::as_array_mut)
                {
                    let before = cids.len();
                    cids.retain(|v| v.as_str() != Some(id));
                    if cids.len() != before {
                        *raw = compact(&g);
                    }
                }
            }
        }
        "RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                if let Some(u) = data.get("user") {
                    record_user(state, u);
                }
                let kind = data.get("type").and_then(Value::as_u64);
                state.relationships.insert(id.to_owned(), (kind, compact(data)));
            }
        }
        "RELATIONSHIP_REMOVE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.relationships.remove(id);
            }
        }
        "VOICE_STATE_UPDATE" => record_voice_state(state, data, None),
        "PRESENCE_UPDATE" => record_presence(state, data),
        "GUILD_MEMBER_LIST_UPDATE" => {
            for op in data["ops"].as_array().into_iter().flatten() {
                for item in op["items"].as_array().into_iter().flatten().chain(op.get("item")) {
                    let member = &item["member"];
                    if member["user"]["bot"].as_bool() == Some(true) {
                        record_user(state, &member["user"]);
                    }
                    record_presence(state, &member["presence"]);
                }
            }
        }
        "THREAD_LIST_SYNC" => {
            let guild = data["guild_id"].as_str();
            for thread in data["threads"].as_array().into_iter().flatten() {
                record_channel(state, thread, guild);
            }
            state.read_states.sync_threads(data);
        }
        "THREAD_MEMBER_UPDATE" => state.read_states.joined_thread(&data["id"], true),
        "CHANNEL_UNREAD_UPDATE" | "PASSIVE_UPDATE_V1" | "PASSIVE_UPDATE_V2" => {
            if let Some(guild) = data["guild_id"].as_str() {
                let field = match event {
                    "CHANNEL_UNREAD_UPDATE" => "channel_unread_updates",
                    "PASSIVE_UPDATE_V1" => "channels",
                    _ => "updated_channels",
                };
                state.read_states.channel_updates(guild, &data[field]);
                for update in data[field].as_array().into_iter().flatten() {
                    advance_last_message(state, &update["id"], &update["last_message_id"]);
                }
            }
        }
        "THREAD_MEMBERS_UPDATE" => {
            if let Some(me) = state.me_id.as_deref() {
                if data["removed_member_ids"]
                    .as_array()
                    .is_some_and(|members| members.iter().any(|id| id.as_str() == Some(me)))
                {
                    state.read_states.joined_thread(&data["id"], false);
                }
                if data["added_members"]
                    .as_array()
                    .is_some_and(|members| members.iter().any(|member| member["user_id"].as_str() == Some(me)))
                {
                    state.read_states.joined_thread(&data["id"], true);
                }
            }
        }
        "MESSAGE_CREATE" => {
            let own = state.me_id.is_some() && state.me_id.as_deref() == data["author"]["id"].as_str();
            state
                .read_states
                .message(data, own && data["type"].as_u64() != Some(46));
            record_message(state, data);
            if data["flags"].as_u64().unwrap_or(0) & 64 == 0 {
                advance_last_message(state, &data["channel_id"], &data["id"]);
            }
        }
        "MESSAGE_REACTION_ADD"
        | "MESSAGE_REACTION_REMOVE"
        | "MESSAGE_REACTION_REMOVE_ALL"
        | "MESSAGE_REACTION_REMOVE_EMOJI" => {
            let (Some(ch), Some(id)) = (data["channel_id"].as_str(), data["message_id"].as_str()) else {
                return;
            };
            let own = state.me_id.as_deref().is_some_and(|me| data["user_id"] == me);
            if let Some(cached) = state.message_mut(ch, id)
                && let Ok(mut message) = serde_json::from_str::<Value>(&cached.json)
                && apply_reaction(event, data, &mut message, own)
            {
                cached.set(&message);
                if crate::plugin_api::message_accessories::invalidate(ch, id) {
                    crate::plugin_api::message_decorations::request_redraw();
                }
            }
        }
        "MESSAGE_ACK" => state.read_states.ack(data),
        "MESSAGE_UPDATE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) {
                state.update_history_read(ch, id, data.as_object());
                let cached = state.message_mut(ch, id);
                if let Some(existing) = cached {
                    if let Ok(mut parsed) = serde_json::from_str::<Value>(&existing.json)
                        && let (Some(dst), Some(src)) = (parsed.as_object_mut(), data.as_object())
                    {
                        dst.extend(src.iter().map(|(key, value)| (key.clone(), value.clone())));
                        existing.set(&parsed);
                    }
                    clear_historical_message_fields(id, data.as_object());
                } else if let Some(fields) = data.as_object() {
                    reconcile_historical_message_fields(id, fields);
                }
                crate::api::gateway::supersede_message_patch(ch, id, data.as_object());
                let cleared = clear_rendered_message_fields(id, data);
                if crate::plugin_api::message_accessories::invalidate(ch, id) || cleared {
                    crate::plugin_api::message_decorations::request_redraw();
                }
            }
        }
        "MESSAGE_DELETE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) {
                crate::api::gateway::supersede_message_patch(ch, id, None);
                clear_historical_message_fields(id, None);
                state.update_history_read(ch, id, None);
                state
                    .history
                    .retain(|(channel, message)| channel != ch || message.id != id);
                if let Some(list) = state.messages.get_mut(ch) {
                    list.retain(|m| m.id != id);
                }
            }
        }
        "MESSAGE_DELETE_BULK" => {
            if let (Some(ch), Some(ids)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("ids").and_then(Value::as_array),
            ) {
                for id in ids.iter().filter_map(Value::as_str) {
                    crate::api::gateway::supersede_message_patch(ch, id, None);
                    clear_historical_message_fields(id, None);
                    state.update_history_read(ch, id, None);
                }
                let was_deleted = |message: &CachedMessage| ids.iter().any(|id| id.as_str() == Some(&message.id));
                state
                    .history
                    .retain(|(channel, message)| channel != ch || !was_deleted(message));
                if let Some(list) = state.messages.get_mut(ch) {
                    list.retain(|message| !was_deleted(message));
                }
            }
        }
        _ => {}
    }
}

/// Fast zero-re-serialization JSON query interface called from QuickJS (`equicord.stores.*`).
pub fn query_json(op: &str, arg1: &str, arg2: &str) -> String {
    match op {
        "me" => with_state(|s| s.me.as_deref().unwrap_or("null").to_owned()).unwrap_or_else(|| "null".to_owned()),
        "status" => with_state(|s| {
            let status_json = serde_json::to_string(&s.status).unwrap_or_else(|_| "\"online\"".to_owned());
            format!(r#"{{"status":{status_json},"activities":{}}}"#, s.self_activities)
        })
        .unwrap_or_else(|| r#"{"status":"online","activities":[]}"#.to_owned()),
        "user" => {
            if let Some(Some(user)) = with_state(|s| s.users.get(arg1).map(|u| u.to_string())) {
                return user;
            }
            #[cfg(any(windows, target_os = "macos"))]
            if let Some(user) = arg1.parse().ok().and_then(crate::api::users::get) {
                return user.to_string();
            }
            "null".to_owned()
        }
        "guild" => with_state(|s| s.guilds.get(arg1).map_or("null", |v| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "guildSettings" => with_state(|s| join_json_array(s.guild_settings.values().map(|v| v.as_ref())))
            .unwrap_or_else(|| "[]".to_owned()),
        "guilds" => {
            with_state(|s| join_json_array(s.guilds.values().map(|v| v.as_ref()))).unwrap_or_else(|| "[]".to_owned())
        }
        "channel" => with_state(|s| s.channels.get(arg1).map_or("null", |(_, v)| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "channels" => with_state(|s| {
            join_json_array(
                s.channels
                    .values()
                    .filter(|(gid, _)| arg1.is_empty() || gid.as_deref() == Some(arg1))
                    .map(|(_, v)| v.as_ref()),
            )
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "cachedDmSummaries" => {
            let Some(user) = with_state(|s| s.me_id.as_deref()?.parse::<u64>().ok()).flatten() else {
                return "[]".to_owned();
            };
            let Some(cache) = crate::sqlite::Db::cache(user) else {
                return "[]".to_owned();
            };
            let rows = cache.rows::<6>(
                c"SELECT substr(c.k,22), substr(m.k,22),
                json_extract(CAST(m.v AS TEXT),'$.author.id'),
                instr(json_extract(CAST(m.v AS TEXT),'$.content'),'?')>0,
                json_extract(CAST(m.v AS TEXT),'$.author.bot'),
                json_extract(CAST(c.v AS TEXT),'$.type')
                FROM channels c JOIN messages m
                ON m.k=substr(c.k,22)||':'||printf('%020d',json_extract(CAST(c.v AS TEXT),'$.last_message_id'))
                WHERE c.k LIKE '00000000000000000000:%'
                AND json_extract(CAST(c.v AS TEXT),'$.type') IN (1,3)",
            );
            let entries: Vec<_> = rows
                .unwrap_or_default()
                .into_iter()
                .filter(|row| row[2] != 0)
                .map(|[channel, message, author, question, bot, kind]| {
                    json!({
                        "channel_id":channel.to_string(), "id":message.to_string(), "authorId":author.to_string(),
                        "hasQuestion":question != 0, "isBot":bot != 0, "group":kind == 3
                    })
                })
                .collect();
            serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_owned())
        }
        "unreadChannels" => {
            // Phoenix can send only changes at READY. Read the local snapshot once per click,
            // outside the client lock, then recheck each batch against live gateway events.
            if arg1.is_empty()
                && let Some(user) = with_state(|s| s.me_id.as_deref()?.parse::<u64>().ok()).flatten()
                && let Some(rows) = ReadStates::cached(user)
            {
                with_state_mut(|s| {
                    if s.me_id.as_deref() == Some(&user.to_string()) {
                        s.read_states.merge_cache(rows);
                    }
                });
            }
            with_state(|s| s.read_states.unread(arg1)).unwrap_or_else(|| "[]".to_owned())
        }
        "relationship" => with_state(|s| s.relationships.get(arg1).map_or("null", |(_, v)| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "relationships" => with_state(|s| {
            let want_type: Option<u64> = if arg1.is_empty() { None } else { arg1.parse().ok() };
            join_json_array(
                s.relationships
                    .values()
                    .filter(|(kind, _)| want_type.is_none_or(|t| *kind == Some(t)))
                    .map(|(_, v)| v.as_ref()),
            )
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "voiceState" => with_state(|s| s.voice_states.get(arg1).map_or("null", |(_, v)| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "voiceStates" => with_state(|s| join_json_array(s.voice_states.values().map(|(_, v)| v.as_ref())))
            .unwrap_or_else(|| "[]".to_owned()),
        "voiceChannelUsers" => with_state(|s| {
            join_json_array(
                s.voice_states
                    .values()
                    .filter(|(cid, _)| cid == arg1)
                    .map(|(_, v)| v.as_ref()),
            )
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "presence" => with_state(|s| s.presences.get(arg1).map_or("null", |v| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "presenceByActivity" if !arg1.is_empty() => with_state(|s| {
            let needle = format!("\"id\":{}", json!(arg1));
            let mut matches = s.presences.values().filter(|raw| {
                raw.contains(&needle)
                    && serde_json::from_str::<Value>(raw).is_ok_and(|presence| {
                        presence["activities"]
                            .as_array()
                            .is_some_and(|activities| activities.iter().any(|activity| activity["id"] == arg1))
                    })
            });
            let first = matches.next()?;
            matches.next().is_none().then(|| first.to_string())
        })
        .flatten()
        .unwrap_or_else(|| "null".to_owned()),
        "messages" => {
            let limit: usize = arg2.parse().ok().unwrap_or(MAX_MESSAGES_PER_CHANNEL);
            let live: Vec<(String, Box<str>)> = with_state(|s| {
                s.messages
                    .get(arg1)
                    .map(|list| list.iter().map(|m| (m.id.clone(), m.json.clone())).collect())
            })
            .flatten()
            .unwrap_or_default();
            let mut merged = Vec::new();
            if live.len() < limit {
                merged.extend(
                    phoenix_messages(arg1, None, limit)
                        .into_iter()
                        .filter(|message| {
                            message
                                .get("id")
                                .and_then(Value::as_str)
                                .is_some_and(|id| live.iter().all(|(seen, _)| seen != id))
                        })
                        .map(|message| compact(&Value::Object(message))),
                );
            }
            merged.extend(live.into_iter().map(|(_, json)| json));
            let skip = merged.len().saturating_sub(limit);
            join_json_array(merged.iter().skip(skip).map(AsRef::as_ref))
        }
        "message" => {
            let mut cached = with_state(|s| s.message(arg1, arg2).map(|m| m.json.clone())).flatten();
            if cached.is_none() {
                cached = phoenix_messages(arg1, Some(arg2), 1)
                    .pop()
                    .map(|message| compact(&Value::Object(message)));
            }
            let Some(fields) = historical_message_fields(arg1, arg2, cached.is_some()) else {
                return cached.map_or_else(|| "null".to_owned(), String::from);
            };
            let mut message = cached
                .and_then(|m| serde_json::from_str::<Map<String, Value>>(&m).ok())
                .unwrap_or_else(|| {
                    Map::from_iter([
                        ("id".to_owned(), Value::from(arg2)),
                        ("channel_id".to_owned(), Value::from(arg1)),
                    ])
                });
            message.extend(Arc::unwrap_or_clone(fields));
            Value::Object(message).to_string()
        }
        // Phoenix keeps the profiles it fetched as their REST responses, keyed by user and guild.
        "profile" => {
            let guild = (!arg2.is_empty()).then_some(arg2);
            phoenix_cache(phoenix_profiles)
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| entry["key"][0] == arg1 && guild.is_none_or(|guild| entry["key"][1] == guild))
                .max_by_key(|entry| entry["fetched_at_ms"].as_u64())
                .map_or_else(
                    || "null".to_owned(),
                    |mut entry| {
                        let mut profile = entry["value"].take();
                        if crate::api::settings_model::get_or("plugins.NoProfileThemes.enabled", false) {
                            let me = with_state(|s| s.me_id.clone()).flatten();
                            strip_profile_theme(&mut profile, arg1, me.as_deref());
                        }
                        profile.to_string()
                    },
                )
        }
        "profilePronouns" => profile_pronouns(phoenix_cache(phoenix_profiles).unwrap_or_default()).to_string(),
        "profileBanners" => profile_banners(|id| phoenix_profiles(&crate::sqlite::Db::cache(id)?)).to_string(),
        _ => "null".to_owned(),
    }
}

fn strip_profile_theme(profile: &mut Value, user: &str, me: Option<&str>) {
    if me.is_none_or(|id| id == user) {
        return;
    }
    for key in ["user_profile", "guild_member_profile", "user"] {
        if let Some(fields) = profile.get_mut(key).and_then(Value::as_object_mut) {
            fields.remove("theme_colors");
        }
    }
}

fn profile_pronouns(mut profiles: Vec<Value>) -> Value {
    profiles.sort_by_key(|entry| entry["fetched_at_ms"].as_u64());
    let mut names = Map::new();
    for entry in profiles {
        let Some(user) = entry["key"][0].as_str() else { continue };
        for (key, field) in [
            (Some(user.to_owned()), "user_profile"),
            (
                entry["key"][1].as_str().map(|guild| format!("{guild}:{user}")),
                "guild_member_profile",
            ),
        ] {
            let Some(key) = key else { continue };
            let profile = &entry["value"][field];
            if !profile.is_object() {
                continue;
            }
            if let Some(value) = profile["pronouns"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                names.insert(key, Value::from(value));
            } else {
                names.remove(&key);
            }
        }
    }
    Value::Object(names)
}

fn profile_banners(read: impl Fn(u64) -> Option<Vec<Value>>) -> Value {
    let mut accounts = with_state(|s| s.ready_accounts.clone()).unwrap_or_default();
    if let Ok(parked) = PARKED.lock() {
        accounts.extend(parked.iter().flatten().flat_map(|(_, state)| &state.ready_accounts));
    }
    let mut banners = Map::new();
    for entry in accounts.into_iter().filter_map(read).flatten() {
        let (Some(user), Some(banner), Some(time)) = (
            entry["key"][0].as_str(),
            entry["value"]["user_profile"]["banner"].as_str(),
            entry["fetched_at_ms"].as_u64(),
        ) else {
            continue;
        };
        if banners
            .get(user)
            .and_then(|b: &Value| b["fetchedAt"].as_u64())
            .is_some_and(|old| old >= time)
        {
            continue;
        }
        banners.insert(user.to_owned(), json!({ "banner": banner, "fetchedAt": time }));
    }
    Value::Object(banners)
}

fn phoenix_profiles(cache: &crate::sqlite::Db) -> Option<Vec<Value>> {
    let row = cache
        .texts(c"SELECT v FROM meta WHERE k='domain.profiles'", &[])?
        .pop()?;
    let mut domain = serde_json::from_str::<Value>(&row).ok()?;
    let Value::Array(profiles) = domain.get_mut("profiles")?.take() else {
        return None;
    };
    Some(profiles)
}

fn phoenix_cache<R>(read: impl FnOnce(&crate::sqlite::Db) -> Option<R>) -> Option<R> {
    let user = with_state(|s| s.me_id.as_deref()?.parse::<u64>().ok()).flatten()?;
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(u64, crate::sqlite::Db)>> = const { std::cell::RefCell::new(None) };
    }
    CACHE.with_borrow_mut(|open| {
        if open.as_ref().is_none_or(|(owner, _)| *owner != user) {
            *open = crate::sqlite::Db::cache(user).map(|db| (user, db));
        }
        let (_, cache) = open.as_ref()?;
        read(cache)
    })
}

// Phoenix keeps the messages it showed in its cache database, with empty and default fields left out.
fn phoenix_messages(channel: &str, message: Option<&str>, limit: usize) -> Vec<Map<String, Value>> {
    let Ok(channel_id) = channel.parse::<u64>() else {
        return Vec::new();
    };
    let rows = phoenix_cache(|cache| match message.map(str::parse::<u64>) {
        Some(Ok(id)) => cache.texts(
            c"SELECT v FROM messages WHERE k=?1",
            &[format!("{channel_id:020}:{id:020}").as_bytes()],
        ),
        Some(Err(_)) => None,
        None => cache.texts(
            c"SELECT v FROM messages WHERE k>?1 AND k<?2 ORDER BY k DESC LIMIT CAST(?3 AS INTEGER)",
            &[
                format!("{channel_id:020}:").as_bytes(),
                format!("{channel_id:020};").as_bytes(),
                limit.min(MAX_PHOENIX_MESSAGES).to_string().as_bytes(),
            ],
        ),
    });
    rows.unwrap_or_default()
        .iter()
        .rev()
        .filter_map(|row| {
            let Ok(Value::Object(mut fields)) = serde_json::from_str(row) else {
                return None;
            };
            if fields.get("channel_id").and_then(Value::as_str) != Some(channel) {
                return None;
            }
            for (key, value) in [
                ("content", json!("")),
                ("embeds", json!([])),
                ("attachments", json!([])),
                ("mentions", json!([])),
                ("mention_roles", json!([])),
                ("components", json!([])),
                ("flags", json!(0)),
                ("type", json!(0)),
                ("mention_everyone", json!(false)),
                ("pinned", json!(false)),
                ("tts", json!(false)),
                ("edited_timestamp", Value::Null),
            ] {
                fields.entry(key).or_insert(value);
            }
            Some(fields)
        })
        .collect()
}

/// Convenience JSON Value query helper (used by tests and Rust callers).
#[allow(dead_code)]
pub fn query(op: &str, arg1: &str, arg2: &str) -> Value {
    serde_json::from_str(&query_json(op, arg1, arg2)).unwrap_or(Value::Null)
}

/// The raw `author.id` text of a cached message, without parsing its JSON.
pub fn message_author(channel_id: &str, message_id: &str) -> Option<String> {
    with_state(|s| {
        s.message(channel_id, message_id)?
            .author_id
            .as_deref()
            .map(str::to_owned)
    })
    .flatten()
}

pub fn channel_message_bounds(channel: u64) -> Option<(u64, u64)> {
    with_state(|s| s.read_states.message_bounds(channel)).flatten()
}

/// Fast guild-id lookup for a cached channel snowflake.
pub fn channel_guild_id(channel_id: u64) -> Option<u64> {
    if channel_id == 0 {
        return None;
    }
    let key = channel_id.to_string();
    with_state(|s| {
        s.channels
            .get(&key)
            .and_then(|(gid, _)| gid.as_deref())
            .and_then(|gid| gid.parse::<u64>().ok())
    })
    .flatten()
}

/// Returns whether a cached guild already has full role and channel lists populated.
#[cfg(not(test))]
fn guild_needs_hydration(guild_id: u64) -> bool {
    let key = guild_id.to_string();
    with_state(|s| {
        let Some(raw) = s.guilds.get(&key) else {
            return true;
        };
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            return true;
        };
        let roles_empty = v.get("roles").and_then(Value::as_array).is_none_or(Vec::is_empty);
        let channels_empty = v.get("channel_ids").and_then(Value::as_array).is_none_or(Vec::is_empty);
        let owner_missing = v.get("owner_id").and_then(Value::as_str).is_none_or(str::is_empty);
        roles_empty || channels_empty || owner_missing
    })
    .unwrap_or(true)
}

/// Passively hydrate a guild's metadata, roles, and channels via Phoenix's native REST client
/// when Gateway READY only delivered a partial/cached guild shell.
pub fn hydrate_guild_async(guild_id: u64) {
    #[cfg(test)]
    {
        let _ = guild_id;
    }
    #[cfg(not(test))]
    {
        if !crate::plugin_api::extensions::is_snowflake(guild_id) || !guild_needs_hydration(guild_id) {
            return;
        }
        {
            let mut guard = HYDRATED_GUILDS.lock().unwrap_or_else(|e| e.into_inner());
            let map = guard.get_or_insert_with(HashMap::new);
            let now = Instant::now();
            if map.get(&guild_id).is_some_and(|t| now.duration_since(*t) < HYDRATE_TTL) {
                return;
            }
            if !map.contains_key(&guild_id) && map.len() >= MAX_HYDRATED_GUILDS {
                map.retain(|_, t| now.duration_since(*t) < HYDRATE_TTL);
                if map.len() >= MAX_HYDRATED_GUILDS
                    && let Some(oldest) = map.iter().min_by_key(|&(_, &t)| t).map(|(&k, _)| k)
                {
                    map.remove(&oldest);
                }
            }
            map.insert(guild_id, now);
        }
        let gid_str = guild_id.to_string();
        let req_guild = json!({ "method": "GET", "path": format!("/guilds/{gid_str}") }).to_string();
        crate::api::rest::send(&req_guild, move |res| {
            if let Ok(resp) = res
                && (200..300).contains(&resp.status)
                && let Ok(guild_val) = serde_json::from_str::<Value>(&resp.text)
            {
                with_state_mut(|s| record_guild(s, &guild_val, None));
            }
        });
        let gid_str2 = guild_id.to_string();
        let req_ch = json!({ "method": "GET", "path": format!("/guilds/{gid_str2}/channels") }).to_string();
        crate::api::rest::send(&req_ch, move |res| {
            if let Ok(resp) = res
                && (200..300).contains(&resp.status)
                && let Ok(Value::Array(channels)) = serde_json::from_str::<Value>(&resp.text)
            {
                with_state_mut(|s| {
                    let mut cids = Vec::with_capacity(channels.len());
                    for ch in &channels {
                        if let Some(cid) = ch.get("id").and_then(Value::as_str)
                            && !cids.iter().any(|v: &Value| v.as_str() == Some(cid))
                        {
                            cids.push(Value::String(cid.to_owned()));
                        }
                        record_channel(s, ch, Some(&gid_str2));
                    }
                    if let Some(raw) = s.guilds.get_mut(&gid_str2) {
                        if let Ok(mut g) = serde_json::from_str::<Value>(raw) {
                            let mut merged = g
                                .get("channel_ids")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            for cid in cids {
                                if cid
                                    .as_str()
                                    .is_some_and(|cid_str| !merged.iter().any(|v| v.as_str() == Some(cid_str)))
                                {
                                    merged.push(cid);
                                }
                            }
                            g["channel_ids"] = Value::Array(merged);
                            *raw = compact(&g);
                        }
                    } else {
                        let shell = json!({
                            "id": gid_str2,
                            "channel_ids": cids,
                        });
                        s.guilds.insert(gid_str2.clone(), compact(&shell));
                    }
                });
            }
        });
    }
}

fn record_message_page(body: &str) {
    if let Ok(Value::Array(mut msgs)) = serde_json::from_str::<Value>(body) {
        // Discord returns newest-first; store oldest-first to match MESSAGE_CREATE order.
        msgs.reverse();
        with_state_mut(|s| {
            for m in &msgs {
                record_message(s, m);
            }
        });
    }
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn queue_history_read(channel: u64, message: u64, now: Instant) -> Option<Instant> {
    let channel_id = channel.to_string();
    let mut worker = None;
    with_state_mut(|state| {
        state.history_queue.retain(|&(id, _)| id == channel);
        if state.message(&channel_id, &message.to_string()).is_some()
            || state
                .history_read
                .as_ref()
                .is_some_and(|read| read.channel == channel_id && read.message == message)
            || state.history_queue.contains(&(channel, message))
        {
            return;
        }
        if state.history_queue.len() == MAX_HISTORY_REQUESTS {
            state.history_queue.pop_front();
        }
        state.history_queue.push_back((channel, message));
        if state.history_worker.is_none() {
            state.history_worker = Some(now);
            worker = Some(now);
        }
    });
    worker
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
enum HistoryWork {
    Read {
        channel: u64,
        message: u64,
        started: Instant,
    },
    Wait(Duration),
    Done,
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn next_history_read(worker: Instant, active_channel: u64, now: Instant) -> HistoryWork {
    let mut work = HistoryWork::Done;
    with_state_mut(|state| {
        if state.history_worker != Some(worker) {
            return;
        }
        let channel_id = active_channel.to_string();
        while let Some(&(channel, message)) = state.history_queue.front() {
            if channel != active_channel || state.message(&channel_id, &message.to_string()).is_some() {
                state.history_queue.pop_front();
                continue;
            }
            if let Some(last) = state.history_read_started {
                let remaining = HISTORY_READ_INTERVAL.saturating_sub(now.duration_since(last));
                if !remaining.is_zero() {
                    work = HistoryWork::Wait(remaining);
                    return;
                }
            }
            state.history_queue.pop_front();
            state.history_read_started = Some(now);
            state.history_read = Some(HistoryRead {
                channel: channel_id,
                message,
                started: now,
                changed: HashMap::new(),
                stale: false,
            });
            work = HistoryWork::Read {
                channel,
                message,
                started: now,
            };
            return;
        }
        state.history_worker = None;
    });
    work
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn finish_history_read(started: Instant, page: Option<Vec<Value>>) {
    let mut redraw = false;
    with_state_mut(|state| {
        let Some(mut read) = state.history_read.take_if(|read| read.started == started) else {
            return;
        };
        let Some(page) = page.filter(|_| !read.stale) else {
            return;
        };
        for mut message in page.into_iter().take(50) {
            let Some(fields) = message.as_object_mut() else {
                continue;
            };
            let Some(id) = fields
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| id.parse().is_ok_and(crate::plugin_api::extensions::is_snowflake))
                .map(str::to_owned)
            else {
                continue;
            };
            if fields.get("channel_id").and_then(Value::as_str) != Some(&read.channel)
                || state.message(&read.channel, &id).is_some()
            {
                continue;
            }
            match read.changed.remove(&id) {
                Some(None) => continue,
                Some(Some(updated)) => fields.extend(updated),
                None => {}
            }
            if state.history.len() == MAX_HISTORY_MESSAGES {
                state.history.pop_front();
            }
            state
                .history
                .push_back((read.channel.clone(), CachedMessage::new(&id, &message)));
            redraw |= crate::plugin_api::message_accessories::invalidate(&read.channel, &id);
        }
    });
    if redraw {
        crate::plugin_api::message_decorations::request_redraw();
    }
}

// Only rows rendered in the active timeline can start a read, and one page
// warms nearby rows at once. Older pages do not evict the recent message list.
#[cfg(all(not(test), any(windows, target_os = "macos", target_os = "linux")))]
pub(crate) fn hydrate_accessory_history(channel: u64, message: u64) {
    if channel != crate::plugin_api::extensions::live_context().channel_id
        || !crate::plugin_api::extensions::is_snowflake(channel)
        || !crate::plugin_api::extensions::is_snowflake(message)
    {
        return;
    }
    let Some(worker) = queue_history_read(channel, message, Instant::now()) else {
        return;
    };
    // The initial REST lookup can scan the host image. Keep it off the render thread.
    if std::thread::Builder::new()
        .name("equicord-history".to_owned())
        .spawn(move || {
            loop {
                let mut active = crate::plugin_api::extensions::live_context().channel_id;
                if !["message_accessory", "message_decoration"]
                    .into_iter()
                    .any(crate::plugin_api::extensions::has_visible_slot)
                {
                    active = 0;
                }
                match next_history_read(worker, active, Instant::now()) {
                    HistoryWork::Read {
                        channel,
                        message,
                        started,
                    } => {
                        let (sender, receiver) = std::sync::mpsc::channel();
                        crate::api::rest::send_history(channel, message, move |response| {
                            let _ = sender.send(response);
                        });
                        let page = receiver
                            .recv()
                            .ok()
                            .and_then(Result::ok)
                            .filter(|response| (200..300).contains(&response.status))
                            .and_then(|response| serde_json::from_str::<Vec<Value>>(&response.text).ok());
                        finish_history_read(started, page);
                    }
                    HistoryWork::Wait(duration) => std::thread::sleep(duration),
                    HistoryWork::Done => break,
                }
            }
        })
        .is_err()
    {
        with_state_mut(|state| {
            state.history_worker.take_if(|started| *started == worker);
        });
    }
}

/// Passively hydrate an active channel's metadata, parent guild, and recent messages via
/// Phoenix's native REST client when opened from local SQLite cache without gateway history.
pub fn hydrate_channel_async(channel_id: u64) {
    if !crate::plugin_api::extensions::is_snowflake(channel_id) {
        return;
    }
    let key = channel_id.to_string();
    let (has_channel, existing_gid, msg_count) = with_state(|s| {
        let ch = s.channels.get(&key);
        let gid = ch.and_then(|(g, _)| g.as_deref()).and_then(|g| g.parse::<u64>().ok());
        let count = s.messages.get(&key).map_or(0, VecDeque::len);
        (ch.is_some(), gid, count)
    })
    .unwrap_or((false, None, 0));

    if let Some(gid) = existing_gid {
        hydrate_guild_async(gid);
    }
    if has_channel && msg_count >= 10 {
        return;
    }
    {
        let mut guard = HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        let now = Instant::now();
        if map
            .get(&channel_id)
            .is_some_and(|t| now.duration_since(*t) < HYDRATE_TTL)
        {
            return;
        }
        if !map.contains_key(&channel_id) && map.len() >= MAX_HYDRATED_CHANNELS {
            map.retain(|_, t| now.duration_since(*t) < HYDRATE_TTL);
            if map.len() >= MAX_HYDRATED_CHANNELS
                && let Some(oldest) = map.iter().min_by_key(|&(_, &t)| t).map(|(&k, _)| k)
            {
                map.remove(&oldest);
            }
        }
        map.insert(channel_id, now);
    }
    if !has_channel {
        let req_ch = json!({ "method": "GET", "path": format!("/channels/{key}") }).to_string();
        crate::api::rest::send(&req_ch, move |res| {
            if let Ok(resp) = res
                && (200..300).contains(&resp.status)
                && let Ok(ch_val) = serde_json::from_str::<Value>(&resp.text)
            {
                let gid = ch_val
                    .get("guild_id")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<u64>().ok());
                with_state_mut(|s| record_channel(s, &ch_val, None));
                if let Some(gid) = gid {
                    if crate::plugin_api::extensions::live_context().channel_id == channel_id {
                        crate::plugin_api::extensions::record_active_guild(gid);
                    }
                    hydrate_guild_async(gid);
                }
            }
        });
    }
    if msg_count < 10 {
        let req_msgs =
            json!({ "method": "GET", "path": format!("/channels/{channel_id}/messages?limit=50") }).to_string();
        crate::api::rest::send(&req_msgs, move |res| {
            let reason = match res {
                Ok(resp) if (200..300).contains(&resp.status) => return record_message_page(&resp.text),
                Ok(resp) => format!("status {}", resp.status),
                Err(err) => err,
            };
            if reason != "status 429"
                && let Some(map) = HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
            {
                map.remove(&channel_id);
            }
            if reason == "Discord is not ready yet" {
                PENDING_HYDRATE.store(channel_id, Ordering::Relaxed);
            } else if HYDRATE_FAILURE_LOGGED.set(()).is_ok() {
                crate::log(&format!("state: loading a channel's messages failed: {reason}"));
            }
        });
    }
}

pub(crate) fn retry_pending_hydrate() {
    let channel = PENDING_HYDRATE.swap(0, Ordering::Relaxed);
    if channel == 0 {
        return;
    }
    // Called from Phoenix's spawn hook, and the first REST call can scan the host image.
    let _ = std::thread::Builder::new()
        .name("equicord-hydrate".to_owned())
        .spawn(move || hydrate_channel_async(channel));
}

/// Returns any live visual override applied via `equicord.messages.updateMessage(...)` for
/// the given message snowflake.
pub fn message_override(message_id: u64) -> Option<MessageRowOverride> {
    if message_id == 0 {
        return None;
    }
    MESSAGE_OVERRIDES
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|c| c.map.get(&message_id).cloned()))
}

fn historical_message_fields(channel_id: &str, message_id: &str, cached: bool) -> Option<Arc<Map<String, Value>>> {
    let message_id = message_id.parse().ok()?;
    let fields = MESSAGE_OVERRIDES
        .read()
        .ok()?
        .as_ref()?
        .map
        .get(&message_id)?
        .historical_fields
        .clone();
    if fields.is_empty() {
        return None;
    }
    let owns_message = cached
        || channel_id
            .parse()
            .is_ok_and(|channel_id| crate::plugin_api::message_decorations::was_rendered(channel_id, message_id));
    owns_message.then_some(fields)
}

fn clear_historical_message_fields(message_id: &str, fields: Option<&Map<String, Value>>) {
    let Ok(id) = message_id.parse::<u64>() else { return };
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return;
    };
    let Some(cache) = guard.as_mut() else { return };
    let Some(entry) = cache
        .map
        .get_mut(&id)
        .filter(|entry| !entry.historical_fields.is_empty())
    else {
        return;
    };
    if let Some(fields) = fields {
        Arc::make_mut(&mut entry.historical_fields).retain(|key, _| !fields.contains_key(key));
    } else {
        entry.historical_fields = Arc::default();
    }
    if entry.is_empty() {
        cache.remove(id);
    }
}

fn reconcile_historical_message_fields(message_id: &str, fields: &Map<String, Value>) {
    let Ok(id) = message_id.parse::<u64>() else { return };
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return;
    };
    let Some(entry) = guard.as_mut().and_then(|cache| cache.map.get_mut(&id)) else {
        return;
    };
    if entry.historical_fields.is_empty() {
        return;
    }
    let retained = Arc::make_mut(&mut entry.historical_fields);
    for (key, value) in fields {
        if let Some(local) = retained.get_mut(key) {
            *local = value.clone();
        }
    }
}

fn clear_rendered_message_fields(message_id: &str, patch: &Value) -> bool {
    let content_changed = patch.get("content").is_some();
    let embeds_changed = patch.get("embeds").is_some();
    let media_changed = embeds_changed || patch.get("attachments").is_some();
    if !content_changed && !media_changed {
        return false;
    }
    let Ok(id) = message_id.parse::<u64>() else {
        return false;
    };
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return false;
    };
    let Some(cache) = guard.as_mut() else { return false };
    let Some(entry) = cache.map.get_mut(&id) else {
        return false;
    };
    let mut changed = content_changed && entry.content.take().is_some();
    if embeds_changed {
        changed |= entry.embed_title.take().is_some();
        changed |= entry.embed_description.take().is_some();
        changed |= entry.embed_url.take().is_some();
    }
    if media_changed {
        changed |= std::mem::take(&mut entry.media_removed);
    }
    if entry.is_empty() {
        cache.remove(id);
    }
    changed
}

/// Toggles the expanded state of a collapsed deleted message (`collapseDeleted`).
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn toggle_deleted_collapsed(message_id: u64) {
    if message_id == 0 {
        return;
    }
    if let Ok(mut guard) = MESSAGE_OVERRIDES.write()
        && let Some(entry) = guard.as_mut().and_then(|c| c.map.get_mut(&message_id))
    {
        entry.collapsed_expanded = !entry.collapsed_expanded;
    }
}

pub fn reveal_keyword_message(message_id: u64) {
    if let Ok(mut guard) = MESSAGE_OVERRIDES.write()
        && let Some(entry) = guard.as_mut().and_then(|cache| cache.map.get_mut(&message_id))
        && entry.keyword_collapsed
    {
        entry.keyword_expanded = true;
    }
}

fn parse_edit_lines(val: &Value) -> Vec<EditHistoryLine> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut lines = Vec::with_capacity(arr.len().min(16));
    for item in arr.iter().take(16) {
        let suffix = item
            .get("suffix")
            .and_then(Value::as_str)
            .unwrap_or("(edited)")
            .to_owned();
        let mut segments = Vec::new();
        if let Some(segs) = item.get("segments").and_then(Value::as_array) {
            for seg in segs.iter().take(256) {
                let Some(text) = seg.get("text").and_then(Value::as_str) else {
                    continue;
                };
                if text.is_empty() {
                    continue;
                }
                let kind = seg
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("unchanged")
                    .to_owned();
                segments.push(DiffSegment {
                    kind,
                    text: text.to_owned(),
                });
            }
        }
        if !segments.is_empty() || (item.get("suffix").is_some_and(Value::is_string) && !suffix.is_empty()) {
            lines.push(EditHistoryLine { segments, suffix });
        }
    }
    lines
}

/// Applies a partial JSON patch onto a cached message in-place (for `@api/MessageUpdater` parity)
/// AND records a live `MessageRowOverride` so `MessageRow::render` immediately reflects hidden
/// messages, hidden media, edited text, deleted styling, colored edit diffs, or injected embeds
/// even for uncached historical rows.
pub fn patch_message(channel_id: &str, message_id: &str, patch: &Value) -> bool {
    let Some(fields) = patch.as_object() else {
        return false;
    };
    if let Some(display) = fields.get("__equicordDisplayContent") {
        let (Some(original), Some(text)) = (display["original"].as_str(), display["text"].as_str()) else {
            return false;
        };
        return with_state(|state| {
            let message = state.message(channel_id, message_id)?;
            let source: Value = serde_json::from_str(&message.json).ok()?;
            if source["content"].as_str() != Some(original) {
                return None;
            }
            let guild = source["guild_id"]
                .as_str()
                .or_else(|| state.channels.get(channel_id)?.0.as_deref());
            let fields = Map::from_iter([("content".to_owned(), Value::String(text.to_owned()))]);
            Some(crate::api::gateway::queue_message_patch(
                channel_id, message_id, guild, &fields, false,
            ))
        })
        .flatten()
        .unwrap_or(false);
    }
    let mut updated = false;
    let mut refresh_after_delivery = false;
    let message_number = message_id.parse::<u64>().ok();
    let rendered = channel_id
        .parse()
        .ok()
        .zip(message_number)
        .is_some_and(|(channel, message)| crate::plugin_api::message_decorations::was_rendered(channel, message));
    with_state_mut(|state| {
        let mut guild_id = state.channels.get(channel_id).and_then(|(guild, _)| guild.clone());
        if let Some(existing) = state.message_mut(channel_id, message_id) {
            if fields.is_empty() {
                updated = true;
            } else if let Ok(mut parsed) = serde_json::from_str::<Value>(&existing.json)
                && let Some(dst) = parsed.as_object_mut()
            {
                if guild_id.is_none() {
                    guild_id = dst.get("guild_id").and_then(Value::as_str).map(str::to_owned);
                }
                dst.extend(
                    fields
                        .iter()
                        .filter(|(key, _)| crate::api::gateway::is_message_patch_field(key))
                        .map(|(key, value)| (key.clone(), value.clone())),
                );
                existing.set(&parsed);
                updated = true;
            }
        }
        if fields.is_empty() {
            updated |= rendered;
            return;
        }
        if !updated && !rendered && !fields.keys().any(|key| key.starts_with("__equicord")) {
            return;
        }
        if let Some(mid) = message_number.filter(|id| *id != 0) {
            let cached = updated;
            let native = (cached || rendered)
                && crate::api::gateway::queue_message_patch(
                    channel_id,
                    message_id,
                    guild_id.as_deref(),
                    fields,
                    !cached,
                );
            refresh_after_delivery = native && !cached;
            if native {
                clear_rendered_message_fields(message_id, patch);
            }
            if cached {
                clear_historical_message_fields(message_id, Some(fields));
            }
            let visual = apply_rendered_message_patch(mid, patch, native, rendered && !cached);
            updated |= native || visual;
        }
    });
    if updated {
        // Factories with a cached message can see the patch immediately. A
        // historical row must wait for the native message to change first.
        if !refresh_after_delivery {
            crate::plugin_api::message_accessories::invalidate(channel_id, message_id);
        }
        crate::plugin_api::message_decorations::request_redraw();
    }
    updated
}

fn apply_rendered_message_patch(mid: u64, patch: &Value, native: bool, historical: bool) -> bool {
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return false;
    };
    let cache = guard.get_or_insert_with(OverrideCache::default);
    let is_new = !cache.map.contains_key(&mid);
    if is_new && cache.map.len() >= MAX_MESSAGE_OVERRIDES {
        while let Some(oldest) = cache.order.pop_front() {
            if cache.map.remove(&oldest).is_some() {
                break;
            }
        }
    }
    if is_new {
        cache.order.push_back(mid);
    }
    let entry = cache.map.entry(mid).or_default();
    let mut touched = false;
    if historical && let Some(fields) = patch.as_object() {
        for (key, value) in fields
            .iter()
            .filter(|(key, _)| crate::api::gateway::is_message_patch_field(key))
        {
            Arc::make_mut(&mut entry.historical_fields).insert(key.clone(), value.clone());
            touched = true;
        }
    }
    for (key, flag) in [
        ("__equicordHidden", &mut entry.manually_hidden),
        ("__equicordKeywordHidden", &mut entry.keyword_hidden),
        ("__equicordBlockedHidden", &mut entry.blocked_hidden),
        ("__equicordLocalHidden", &mut entry.local_hidden),
    ] {
        if let Some(hidden) = patch.get(key).and_then(Value::as_bool) {
            *flag = hidden;
            touched = true;
        }
    }
    entry.hidden = entry.manually_hidden || entry.keyword_hidden || entry.blocked_hidden || entry.local_hidden;
    if let Some(collapsed) = patch.get("__equicordKeywordCollapsed").and_then(Value::as_bool) {
        if !collapsed || !entry.keyword_collapsed {
            entry.keyword_expanded = false;
        }
        entry.keyword_collapsed = collapsed;
        touched = true;
    }
    if patch.get("__equicordClearMessageLogger").and_then(Value::as_bool) == Some(true) {
        entry.deleted = false;
        entry.highlight_hidden = false;
        entry.collapsed = false;
        entry.collapsed_expanded = false;
        entry.edit_lines.clear();
        entry.has_history = false;
        entry.diff_disabled = false;
        entry.show_edit_diffs = false;
        touched = true;
    }
    if let Some(ml) = patch.get("__equicordMessageLogger").and_then(Value::as_object) {
        if let Some(v) = ml.get("deleted").and_then(Value::as_bool) {
            entry.deleted = v;
            touched = true;
        }
        if let Some(v) = ml.get("deleteStyle").and_then(Value::as_str) {
            entry.delete_style = v.to_owned();
            touched = true;
        }
        if let Some(v) = ml.get("highlightHidden").and_then(Value::as_bool) {
            entry.highlight_hidden = v;
            touched = true;
        }
        if let Some(v) = ml.get("collapsed").and_then(Value::as_bool) {
            entry.collapsed = v;
            touched = true;
        }
        if let Some(v) = ml.get("hasHistory").and_then(Value::as_bool) {
            entry.has_history = v;
            touched = true;
        }
        if let Some(v) = ml.get("diffDisabled").and_then(Value::as_bool) {
            entry.diff_disabled = v;
            touched = true;
        }
        if let Some(v) = ml.get("showEditDiffs").and_then(Value::as_bool) {
            entry.show_edit_diffs = v;
            touched = true;
        }
        if let Some(v) = ml.get("editLines") {
            entry.edit_lines = parse_edit_lines(v);
            touched = true;
        }
    }
    if let Some(hide_media) = patch.get("__equicordHideMedia").and_then(Value::as_bool) {
        let native_media = native && (patch.get("attachments").is_some() || patch.get("embeds").is_some());
        entry.hide_media = hide_media && !native_media;
        entry.media_removed = false;
        touched = true;
    } else if !native
        && patch
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        && patch.get("embeds").and_then(Value::as_array).is_some_and(Vec::is_empty)
    {
        entry.media_removed = true;
        touched = true;
    } else if !native
        && patch
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    {
        entry.media_removed = false;
        touched = true;
    }
    if !native && let Some(content) = patch.get("content").and_then(Value::as_str) {
        entry.content = Some(content.to_owned());
        touched = true;
    }
    if !native && let Some(embeds) = patch.get("embeds").and_then(Value::as_array) {
        if let Some(first) = embeds.first() {
            entry.embed_title = first.get("title").and_then(Value::as_str).map(str::to_owned);
            entry.embed_description = first.get("description").and_then(Value::as_str).map(str::to_owned);
            entry.embed_url = first
                .get("url")
                .or_else(|| first.get("image").and_then(|i| i.get("url")))
                .or_else(|| first.get("thumbnail").and_then(|i| i.get("url")))
                .and_then(Value::as_str)
                .map(str::to_owned);
            touched = true;
        } else {
            entry.embed_title = None;
            entry.embed_description = None;
            entry.embed_url = None;
            touched = true;
        }
    }
    if entry.is_empty() {
        cache.remove(mid);
    }
    touched
}

pub fn server_trace() -> Vec<String> {
    with_state(|state| state.server_trace.clone()).unwrap_or_default()
}

pub fn activities(user_id: u64) -> Vec<Value> {
    let id = user_id.to_string();
    let found = with_state(|s| {
        let bot = s
            .users
            .get(&id)
            .and_then(|user| serde_json::from_str::<Value>(user).ok())
            .is_some_and(|user| user["bot"].as_bool() == Some(true));
        s.presences.get(&id).filter(|_| !bot).cloned()
    })
    .flatten()
    .and_then(|presence| serde_json::from_str::<Value>(&presence).ok());
    match found {
        Some(mut presence) => match presence["activities"].take() {
            Value::Array(activities) => activities.into_iter().filter(|a| !a.is_null()).collect(),
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

pub fn is_guild_owner(guild_id: u64, user_id: u64) -> bool {
    with_state(|s| s.guild_owners.get(&guild_id) == Some(&user_id)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::settings_model::tests::LOCK;

    #[test]
    fn accessory_history_keeps_recent_messages_and_updates_the_same_historical_record() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = "123456789012345678";
        let other_channel = "234567890123456789";
        let historical = "345678901234567890";
        let recent = "456789012345678901";
        let foreign = "567890123456789012";
        ingest(
            "MESSAGE_CREATE",
            &json!({ "id": recent, "channel_id": channel, "content": "current" }).to_string(),
        );

        let now = Instant::now();
        let channel_id = channel.parse().unwrap();
        let historical_id = historical.parse().unwrap();
        assert!(queue_history_read(channel_id, recent.parse().unwrap(), now).is_none());
        let worker = queue_history_read(channel_id, historical_id, now).expect("uncached accessory row");
        let HistoryWork::Read { started, .. } = next_history_read(worker, channel_id, now) else {
            panic!("first page should start")
        };
        assert!(queue_history_read(channel_id, historical_id, now).is_none());
        finish_history_read(
            started,
            Some(vec![
                json!({ "id": recent, "channel_id": channel, "content": "older snapshot" }),
                json!({ "id": historical, "channel_id": channel, "content": "from history",
                "author": { "id": foreign }, "attachments": [{ "filename": "fixture.txt" }] }),
                json!({ "id": foreign, "channel_id": other_channel, "content": "wrong channel" }),
            ]),
        );

        assert_eq!(query("message", channel, recent)["content"], "current");
        assert_eq!(query("messages", channel, "")[0]["id"], recent);
        assert_eq!(query("messages", channel, "").as_array().unwrap().len(), 1);
        assert_eq!(
            query("message", channel, historical)["attachments"][0]["filename"],
            "fixture.txt"
        );
        assert_eq!(message_author(channel, historical).as_deref(), Some(foreign));
        assert!(query("message", other_channel, foreign).is_null());
        assert!(patch_message(
            channel,
            historical,
            &json!({ "content": "local update" })
        ));
        assert_eq!(query("message", channel, historical)["content"], "local update");
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": historical, "channel_id": channel, "content": "newer" }).to_string(),
        );
        assert_eq!(query("message", channel, historical)["content"], "newer");
        ingest(
            "MESSAGE_DELETE",
            &json!({ "id": historical, "channel_id": channel }).to_string(),
        );
        assert!(query("message", channel, historical).is_null());
    }

    #[test]
    fn accessory_history_does_not_revive_a_deleted_message_from_an_in_flight_page() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = "123456789012345678";
        let historical = "345678901234567890";
        let neighbor = "456789012345678901";
        let now = Instant::now();
        let channel_id = channel.parse().unwrap();
        let worker = queue_history_read(channel_id, historical.parse().unwrap(), now).unwrap();
        let HistoryWork::Read { started, .. } = next_history_read(worker, channel_id, now) else {
            panic!("first page should start")
        };
        ingest(
            "MESSAGE_DELETE_BULK",
            &json!({ "channel_id": channel, "ids": [historical] }).to_string(),
        );
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": neighbor, "channel_id": channel, "content": "newer" }).to_string(),
        );
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": neighbor, "channel_id": channel, "pinned": true }).to_string(),
        );
        finish_history_read(
            started,
            Some(vec![
                json!({ "id": historical, "channel_id": channel, "content": "stale" }),
                json!({ "id": neighbor, "channel_id": channel, "content": "still available" }),
            ]),
        );
        assert!(query("message", channel, historical).is_null());
        let retained = query("message", channel, neighbor);
        assert_eq!(retained["content"], "newer");
        assert_eq!(retained["pinned"], true);
    }

    #[test]
    fn requests_for_uncovered_accessory_rows_wait_without_being_lost() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345678;
        let first = 234567890123456789;
        let neighbor = 345678901234567890;
        let further = 456789012345678901;
        let now = Instant::now();
        let worker = queue_history_read(channel, first, now).unwrap();
        let HistoryWork::Read { started, .. } = next_history_read(worker, channel, now) else {
            panic!("first page should start")
        };
        assert!(queue_history_read(channel, neighbor, now).is_none());
        assert!(queue_history_read(channel, further, now).is_none());
        finish_history_read(
            started,
            Some(vec![
                json!({ "id": neighbor.to_string(), "channel_id": channel.to_string(), "content": "from first page" }),
            ]),
        );
        assert!(
            matches!(next_history_read(worker, channel, now), HistoryWork::Wait(duration) if duration == HISTORY_READ_INTERVAL)
        );
        let second = now + HISTORY_READ_INTERVAL;
        let HistoryWork::Read {
            channel: read_channel,
            message,
            started,
        } = next_history_read(worker, channel, second)
        else {
            panic!("uncovered row should get a second page")
        };
        assert_eq!((read_channel, message), (channel, further));
        assert!(queue_history_read(channel, 543210987654321098, second).is_none());
        finish_history_read(started, None);
        assert!(matches!(
            next_history_read(worker, 765432109876543210, second),
            HistoryWork::Done
        ));
    }

    #[test]
    fn local_message_patch_delivers_native_fields_without_a_second_message_card() {
        use crate::api::gateway;

        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let channel = "123456789012345678";
        let message = "234567890123456789";
        let deleted_message = "345678901234567890";
        let guild = "456789012345678901";
        reset();
        for id in [message, deleted_message] {
            ingest(
                "MESSAGE_CREATE",
                &json!({ "id": id, "channel_id": channel, "guild_id": guild, "content": "original", "pinned": true })
                    .to_string(),
            );
        }
        gateway::enable_local();
        let patched = patch_message(
            channel,
            message,
            &json!({
                "id": "conflicting-id",
                "channel_id": "conflicting-channel",
                "guild_id": "conflicting-guild",
                "content": "**local**",
                "embeds": [{"title": "local embed"}],
                "attachments": [],
                "__equicordHideMedia": true
            }),
        );
        let after_patch = message_override(message.parse().unwrap());
        let cached: Value = serde_json::from_str(&query_json("message", channel, message)).unwrap();
        let patched_deleted = patch_message(channel, deleted_message, &json!({ "content": "pending" }));
        let refreshed = patch_message(channel, message, &json!({}));
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": message, "channel_id": channel, "content": "server" }).to_string(),
        );
        ingest(
            "MESSAGE_DELETE",
            &json!({ "id": deleted_message, "channel_id": channel }).to_string(),
        );
        let frames: Vec<_> = std::iter::from_fn(gateway::next_local_frame).collect();
        gateway::disable_local();
        reset();

        assert!(patched && patched_deleted && refreshed);
        assert!(after_patch.is_none());
        assert_eq!(cached["id"], message);
        assert_eq!(cached["channel_id"], channel);
        assert_eq!(cached["guild_id"], guild);
        assert_eq!(cached["content"], "**local**");
        assert_eq!(cached["pinned"], true);
        assert_eq!(frames.len(), 1);
        let update = frames[0].updated_message.as_ref().expect("local message patch");
        assert_eq!(
            (update.channel_id.as_str(), update.message_id.as_str()),
            (channel, message)
        );
        assert!(
            !update.refresh_accessories,
            "the cached message already refreshed its accessories"
        );
        let frame: Value = serde_json::from_slice(&frames[0].bytes).unwrap();
        assert_eq!(
            frame,
            json!({
                "op": 0, "s": null, "t": "MESSAGE_UPDATE", "d": {
                    "id": message, "channel_id": channel, "guild_id": guild,
                    "embeds": [{"title": "local embed"}], "attachments": []
                }
            })
        );
    }

    #[test]
    fn member_list_rows_bring_the_activities_of_members_but_not_of_bots() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let member = |id: &str, bot: bool, name: &str| {
            json!({ "member": {
                "user": { "id": id, "username": "nobody", "bot": bot },
                "presence": { "user": { "id": id }, "status": "online", "activities": [{ "name": name, "type": 0 }] }
            } })
        };
        let ops = json!({ "guild_id": "100", "ops": [
            { "op": "SYNC", "range": [0, 99], "items": [
                { "group": { "id": "online", "count": 2 } },
                member("848339671629299742", false, "Old"),
                member("1", true, "Bot game")
            ] },
            { "op": "UPDATE", "index": 1, "item": member("848339671629299742", false, "New") }
        ] });
        ingest("GUILD_MEMBER_LIST_UPDATE", &ops.to_string());
        assert_eq!(activities(848339671629299742)[0]["name"], "New");
        assert!(activities(1).is_empty());
        let gone = json!({ "user": { "id": "848339671629299742" }, "status": "online", "activities": [] });
        ingest("PRESENCE_UPDATE", &gone.to_string());
        assert!(activities(848339671629299742).is_empty());
    }

    #[test]
    fn a_cached_message_knows_its_author_through_edits_and_deletes() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let message = |id: &str, author: &str| {
            let username = if author == "1" { "nobody" } else { "prism" };
            json!({ "id": id, "channel_id": "200", "content": "hi", "author": { "id": author, "username": username } })
                .to_string()
        };
        ingest("MESSAGE_CREATE", &message("300", "390884143749136386"));
        ingest("MESSAGE_CREATE", &message("301", "1"));
        assert_eq!(message_author("200", "300").as_deref(), Some("390884143749136386"));
        assert_eq!(message_author("200", "301").as_deref(), Some("1"));
        assert_eq!(message_author("200", "302"), None);
        assert_eq!(message_author("201", "300"), None);

        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": "300", "channel_id": "200", "content": "edited" }).to_string(),
        );
        assert_eq!(message_author("200", "300").as_deref(), Some("390884143749136386"));
        assert!(patch_message("200", "300", &json!({ "author": { "id": "1" } })));
        assert_eq!(message_author("200", "300").as_deref(), Some("1"));
        ingest("MESSAGE_CREATE", &message("300", "390884143749136386"));
        assert_eq!(message_author("200", "300").as_deref(), Some("390884143749136386"));

        ingest(
            "MESSAGE_DELETE",
            &json!({ "id": "300", "channel_id": "200" }).to_string(),
        );
        assert_eq!(message_author("200", "300"), None);
        assert_eq!(message_author("200", "301").as_deref(), Some("1"));

        ingest("MESSAGE_CREATE", &message("303", "+390884143749136386"));
        assert_eq!(message_author("200", "303").as_deref(), Some("+390884143749136386"));
        ingest(
            "MESSAGE_CREATE",
            &json!({ "id": "304", "channel_id": "200", "content": "hi" }).to_string(),
        );
        assert_eq!(message_author("200", "304"), None);

        ingest(
            "MESSAGE_DELETE_BULK",
            &json!({ "ids": ["301", "999"], "channel_id": "200" }).to_string(),
        );
        assert_eq!(message_author("200", "301"), None);
        assert_eq!(message_author("200", "303").as_deref(), Some("+390884143749136386"));

        let page = |id: &str, author: &str| json!({ "id": id, "channel_id": "201", "author": { "id": author } });
        record_message_page(&json!([page("401", "390884143749136386"), page("400", "1")]).to_string());
        assert_eq!(message_author("201", "400").as_deref(), Some("1"));
        assert_eq!(message_author("201", "401").as_deref(), Some("390884143749136386"));

        for i in 0..=MAX_MESSAGES_PER_CHANNEL {
            let id = (500 + i).to_string();
            let author = if i == 0 { "1" } else { "390884143749136386" };
            ingest("MESSAGE_CREATE", &message(&id, author));
        }
        assert_eq!(message_author("200", "500"), None);
        assert_eq!(message_author("200", "501").as_deref(), Some("390884143749136386"));
        assert_eq!(message_author("200", "600").as_deref(), Some("390884143749136386"));
    }

    #[test]
    fn cached_profile_themes_are_hidden_only_for_other_users() {
        let original = json!({
            "user": { "id": "123", "theme_colors": [1, 2] },
            "user_profile": { "theme_colors": [3, 4], "banner": "image" },
            "guild_member_profile": { "theme_colors": [5, 6], "bio": "about" }
        });
        let mut profile = original.clone();
        for me in [None, Some("123")] {
            strip_profile_theme(&mut profile, "123", me);
            assert_eq!(profile, original);
        }
        strip_profile_theme(&mut profile, "123", Some("456"));
        assert_eq!(
            profile,
            json!({
                "user": { "id": "123" },
                "user_profile": { "banner": "image" },
                "guild_member_profile": { "bio": "about" }
            })
        );
    }

    #[test]
    fn cached_pronouns_keep_guild_overrides_and_respect_cleared_profiles() {
        let profiles = vec![
            json!({"key":["1","10"],"fetched_at_ms":30,"value":{"user_profile":{"pronouns":" they "},"guild_member_profile":{"pronouns":null}}}),
            json!({"key":["1","10"],"fetched_at_ms":10,"value":{"user_profile":{"pronouns":"old"},"guild_member_profile":{"pronouns":"old"}}}),
            json!({"key":["1","11"],"fetched_at_ms":20,"value":{"guild_member_profile":{"pronouns":"she"}}}),
        ];
        assert_eq!(profile_pronouns(profiles), json!({"1":"they", "11:1":"she"}));
    }

    #[test]
    fn banner_refresh_uses_the_newest_profile_across_ready_accounts() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        for accounts in [["848339671629299742", "1"], ["1", "848339671629299742"]] {
            reset();
            for id in accounts {
                ingest("READY", &json!({ "user": { "id": id } }).to_string());
            }
            let banners = profile_banners(|id| {
                let (banner, time) = if id == 1 { ("old", 10) } else { ("new", 20) };
                Some(vec![json!({
                    "key": ["1", null],
                    "value": { "user_profile": { "banner": banner } },
                    "fetched_at_ms": time
                })])
            });
            assert_eq!(banners, json!({ "1": { "banner": "new", "fetchedAt": 20 } }));
        }
    }

    #[test]
    fn server_trace_only_contains_strings_from_the_latest_ready() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest("READY", r#"{"_trace":["first",null,42," ","second"]}"#);
        assert_eq!(server_trace(), ["first", "second"]);
        ingest("READY", "{}");
        assert!(server_trace().is_empty());
    }

    #[test]
    fn ready_keeps_the_self_member_of_each_guild_from_merged_members() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [
                    { "id": "5000", "members": [{ "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }] },
                    { "id": "5001" }
                ],
                "merged_members": [
                    [{ "user_id": "390884143749136386", "roles": ["6000"] }],
                    [{ "user_id": "1", "roles": ["6002"] }]
                ]
            })
            .to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([
                { "user_id": "390884143749136386", "user": { "id": "390884143749136386" }, "roles": ["6000"] },
                { "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }
            ])
        );
        assert_eq!(query("guild", "5001", "")["members"], json!([]));
        ingest("GUILD_UPDATE", &json!({ "id": "5000", "name": "Renamed" }).to_string());
        assert_eq!(query("guild", "5000", "")["members"][0]["roles"], json!(["6000"]));
        reset();
    }

    #[test]
    fn a_self_member_update_replaces_the_self_roles_and_ignores_other_members() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [{ "id": "5000", "members": [{ "user": { "id": "1", "username": "nobody" }, "roles": [] }] }],
                "merged_members": [[{ "user_id": "390884143749136386", "roles": [] }]]
            })
            .to_string(),
        );
        ingest(
            "GUILD_MEMBER_UPDATE",
            &json!({ "guild_id": "5000", "user": { "id": "390884143749136386", "username": "prism" }, "roles": ["6000"] })
                .to_string(),
        );
        ingest(
            "GUILD_MEMBER_UPDATE",
            &json!({ "guild_id": "5000", "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }).to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([
                { "user": { "id": "390884143749136386", "username": "prism" }, "roles": ["6000"] },
                { "user": { "id": "1", "username": "nobody" }, "roles": [] }
            ])
        );
        reset();
    }

    #[test]
    fn a_self_member_listed_by_user_id_alone_is_not_kept_twice() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [{ "id": "5000", "members": [
                    { "user_id": "390884143749136386", "roles": ["6001"] },
                    { "user_id": "1", "roles": [] }
                ] }],
                "merged_members": [[{ "user_id": "390884143749136386", "roles": ["6000"] }]]
            })
            .to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([
                { "user_id": "390884143749136386", "user": { "id": "390884143749136386" }, "roles": ["6000"] },
                { "user_id": "1", "roles": [] }
            ])
        );
        reset();
    }

    #[test]
    fn a_member_chunk_replaces_a_member_stored_by_user_id_alone() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [{ "id": "5000", "members": [{ "user_id": "1", "roles": [] }] }]
            })
            .to_string(),
        );
        ingest(
            "GUILD_MEMBERS_CHUNK",
            &json!({ "guild_id": "5000", "members": [{ "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }] })
                .to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([{ "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }])
        );
        reset();
    }

    #[test]
    fn a_partial_guild_keeps_what_the_cache_knew_and_takes_the_changes() {
        let mut state = ClientState::default();
        let cached = json!({
            "id": "1", "properties": { "name": "Prism", "owner_id": "7" },
            "roles": [{ "id": "1", "name": "everyone" }, { "id": "2", "name": "old" }, { "id": "3", "name": "gone" }],
            "channels": [{ "id": "10", "type": 0, "name": "general" }, { "id": "11", "type": 0, "name": "deleted" }],
        });
        record_guild(&mut state, &cached, None);
        let partial = json!({
            "id": "1", "data_mode": "partial",
            "partial_updates": {
                "roles": [{ "id": "2", "name": "new" }], "deleted_role_ids": ["3"],
                "channels": [{ "id": "12", "type": 0, "name": "added" }], "deleted_channel_ids": ["11"],
            },
        });
        record_guild(&mut state, &partial, None);
        let guild: Value = serde_json::from_str(&state.guilds["1"]).unwrap();
        assert_eq!(guild["name"], "Prism");
        assert_eq!(guild["owner_id"], "7");
        assert_eq!(guild["channel_ids"], json!(["10", "12"]));
        assert_eq!(
            guild["roles"],
            json!([{ "id": "1", "name": "everyone" }, { "id": "2", "name": "new" }])
        );
        assert!(!state.channels.contains_key("11"));
    }

    #[test]
    fn a_background_account_stays_apart_until_it_is_on_screen() {
        reset();
        let me = || with_state(|s| s.me_id.clone()).flatten();
        ingest("READY", r#"{"user":{"id":"100"}}"#);
        ingest_background(
            2,
            "READY",
            r#"{"user":{"id":"200"},"private_channels":[{"id":"20","type":1}]}"#,
        );
        assert_eq!(me().as_deref(), Some("100"));
        assert_eq!(query("channel", "20", ""), Value::Null);
        switch_account(1, 2);
        assert_eq!(me().as_deref(), Some("200"));
        assert_ne!(query("channel", "20", ""), Value::Null);
        switch_account(2, 1);
        assert_eq!(me().as_deref(), Some("100"));
        reset();
    }

    #[test]
    fn a_guild_owner_is_known_from_ready_and_forgotten_on_delete() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "848339671629299742", "username": "thororen" },
                "guilds": [{ "id": "100", "name": "Test", "owner_id": "848339671629299742" }]
            })
            .to_string(),
        );
        assert!(is_guild_owner(100, 848339671629299742));
        assert!(!is_guild_owner(100, 1));
        ingest("GUILD_DELETE", &json!({ "id": "100" }).to_string());
        assert!(!is_guild_owner(100, 848339671629299742));
    }
}
