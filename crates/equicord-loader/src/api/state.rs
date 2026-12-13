// Shared live Discord client state populated once in Rust from inbound Gateway events,
// mirroring original Equicord's core stores (UserStore, GuildStore, ChannelStore,
// RelationshipStore, VoiceStateStore, PresenceStore, MessageStore) without every plugin
// re-parsing multi-megabyte READY payloads in JS.
//
// Entries are stored as compact serialized JSON (`Box<str>`) with strict cardinality caps
// rather than `serde_json::Value` BTreeMap trees (~8-12x lower memory footprint on large
// signed-in accounts, and zero re-serialization overhead on JS store queries).

use std::collections::{HashMap, VecDeque};
#[cfg(not(test))]
use std::sync::Mutex;
use std::sync::RwLock;
#[cfg(not(test))]
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const MAX_USERS: usize = 4096;
const MAX_PRESENCES: usize = 2048;
const MAX_CHANNELS_TRACKED: usize = 128;
const MAX_MESSAGES_PER_CHANNEL: usize = 100;
const MAX_GUILD_MEMBERS: usize = 200;
const MAX_MESSAGE_OVERRIDES: usize = 4096;
#[cfg(not(test))]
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
    pub hide_media: bool,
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
}

impl MessageRowOverride {
    fn is_empty(&self) -> bool {
        !self.hidden
            && !self.hide_media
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
    }
}

#[derive(Default)]
struct OverrideCache {
    map: HashMap<u64, MessageRowOverride>,
    order: VecDeque<u64>,
}

static MESSAGE_OVERRIDES: RwLock<Option<OverrideCache>> = RwLock::new(None);
#[cfg(not(test))]
static HYDRATED_CHANNELS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
#[cfg(not(test))]
static HYDRATED_GUILDS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
#[cfg(not(test))]
const HYDRATE_TTL: Duration = Duration::from_secs(60);

struct ClientState {
    me: Option<Box<str>>,
    me_id: Option<String>,
    status: String,
    self_activities: Box<str>,
    users: HashMap<String, Box<str>>,
    user_order: VecDeque<String>,
    guilds: HashMap<String, Box<str>>,
    guild_owners: HashMap<u64, u64>,
    channels: HashMap<String, (Option<String>, Box<str>)>,
    relationships: HashMap<String, (Option<u64>, Box<str>)>,
    voice_states: HashMap<String, (String, Box<str>)>,
    presences: HashMap<String, Box<str>>,
    presence_order: VecDeque<String>,
    messages: HashMap<String, VecDeque<CachedMessage>>,
    message_channel_order: VecDeque<String>,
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
            status: "online".to_owned(),
            self_activities: "[]".into(),
            users: HashMap::new(),
            user_order: VecDeque::new(),
            guilds: HashMap::new(),
            guild_owners: HashMap::new(),
            channels: HashMap::new(),
            relationships: HashMap::new(),
            voice_states: HashMap::new(),
            presences: HashMap::new(),
            presence_order: VecDeque::new(),
            messages: HashMap::new(),
            message_channel_order: VecDeque::new(),
        }
    }
}

static STATE: RwLock<Option<ClientState>> = RwLock::new(None);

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
            | "USER_SETTINGS_PROTO_UPDATE"
            | "SESSIONS_REPLACE"
            | "GUILD_CREATE"
            | "GUILD_UPDATE"
            | "GUILD_DELETE"
            | "GUILD_ROLE_CREATE"
            | "GUILD_ROLE_UPDATE"
            | "GUILD_ROLE_DELETE"
            | "GUILD_MEMBERS_CHUNK"
            | "GUILD_MEMBER_UPDATE"
            | "CHANNEL_CREATE"
            | "CHANNEL_UPDATE"
            | "CHANNEL_DELETE"
            | "THREAD_CREATE"
            | "THREAD_UPDATE"
            | "THREAD_DELETE"
            | "RELATIONSHIP_ADD"
            | "RELATIONSHIP_UPDATE"
            | "RELATIONSHIP_REMOVE"
            | "VOICE_STATE_UPDATE"
            | "PRESENCE_UPDATE"
            | "GUILD_MEMBER_LIST_UPDATE"
            | "MESSAGE_CREATE"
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
    crate::plugin_api::user_settings::reset();
}

fn record_user(state: &mut ClientState, user: &Value) {
    let Some(id) = user.get("id").and_then(Value::as_str) else {
        return;
    };
    let encoded = compact(user);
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
        "permission_overwrites": ch.get("permission_overwrites").cloned().unwrap_or_else(|| json!([])),
    });
    if let Some(gid) = resolved_guild {
        entry["guild_id"] = Value::String(gid.to_owned());
    }
    let existing_ch: Option<Value> = state
        .channels
        .get(id)
        .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok());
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
            record_voice_state(state, vs, Some(gid));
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
        if let Some(arr) = partial.and_then(|p| p.get(key)).and_then(Value::as_array)
            && !arr.is_empty()
        {
            return Value::Array(arr.clone());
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
        "icon": field("icon").cloned().unwrap_or(Value::Null),
        "owner_id": field("owner_id").cloned().unwrap_or(Value::Null),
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

fn record_voice_state(state: &mut ClientState, vs: &Value, guild_id: Option<&str>) {
    let Some(uid) = vs.get("user_id").and_then(Value::as_str) else {
        return;
    };
    if let Some(u) = vs.get("member").and_then(|m| m.get("user")) {
        record_user(state, u);
    }
    let channel_id = vs.get("channel_id").and_then(Value::as_str);
    if let Some(cid) = channel_id {
        let mut entry = json!({
            "user_id": uid,
            "channel_id": cid,
            "self_mute": vs.get("self_mute").and_then(Value::as_bool).unwrap_or(false),
            "self_deaf": vs.get("self_deaf").and_then(Value::as_bool).unwrap_or(false),
            "mute": vs.get("mute").and_then(Value::as_bool).unwrap_or(false),
            "deaf": vs.get("deaf").and_then(Value::as_bool).unwrap_or(false),
            "self_video": vs.get("self_video").and_then(Value::as_bool).unwrap_or(false),
            "self_stream": vs.get("self_stream").and_then(Value::as_bool).unwrap_or(false),
        });
        if let Some(gid) = guild_id.or_else(|| vs.get("guild_id").and_then(Value::as_str)) {
            entry["guild_id"] = Value::String(gid.to_owned());
        }
        state
            .voice_states
            .insert(uid.to_owned(), (cid.to_owned(), compact(&entry)));
    } else {
        state.voice_states.remove(uid);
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
            while let Some(oldest) = state.presence_order.pop_front() {
                if state.presences.remove(&oldest).is_some() {
                    break;
                }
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
    let list = state.messages.entry(ch.to_owned()).or_default();
    if let Some(existing) = list.iter_mut().find(|m| m.id == id) {
        existing.set(msg);
    } else {
        if list.len() >= MAX_MESSAGES_PER_CHANNEL {
            list.pop_front();
        }
        list.push_back(CachedMessage::new(id, msg));
    }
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
    with_state_mut(|state| match event {
        "READY" => {
            state.users.clear();
            state.user_order.clear();
            state.guilds.clear();
            state.guild_owners.clear();
            state.channels.clear();
            state.relationships.clear();
            state.voice_states.clear();
            state.presences.clear();
            state.presence_order.clear();
            state.messages.clear();
            state.message_channel_order.clear();
            if let Some(user) = data.get("user") {
                state.me_id = user.get("id").and_then(Value::as_str).map(str::to_owned);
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
                for (index, g) in guilds.iter().enumerate() {
                    let me = state
                        .me_id
                        .as_deref()
                        .and_then(|me_id| ready_self_member(&data, index, me_id));
                    record_guild(state, g, me);
                }
            }
        }
        "READY_SUPPLEMENTAL" => {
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
                state.me_id = Some(id.to_owned());
            }
            state.me = Some(compact(&data));
            record_user(state, &data);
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
        "GUILD_CREATE" | "GUILD_UPDATE" => record_guild(state, &data, None),
        "GUILD_DELETE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.guilds.remove(id);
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
                    state.messages.remove(cid);
                    state.message_channel_order.retain(|c| c != cid);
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
            record_channel(state, &data, None);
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
                let cached_gid = state.channels.remove(id).and_then(|(gid, _)| gid);
                state.messages.remove(id);
                state.message_channel_order.retain(|c| c != id);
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
                state.relationships.insert(id.to_owned(), (kind, compact(&data)));
            }
        }
        "RELATIONSHIP_REMOVE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.relationships.remove(id);
            }
        }
        "VOICE_STATE_UPDATE" => record_voice_state(state, &data, None),
        "PRESENCE_UPDATE" => record_presence(state, &data),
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
        "MESSAGE_CREATE" => record_message(state, &data),
        "MESSAGE_UPDATE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) && let Some(list) = state.messages.get_mut(ch)
                && let Some(existing) = list.iter_mut().find(|m| m.id == id)
                && let Ok(mut parsed) = serde_json::from_str::<Value>(&existing.json)
                && let (Some(dst), Some(src)) = (parsed.as_object_mut(), data.as_object())
            {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
                existing.set(&parsed);
            }
        }
        "MESSAGE_DELETE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) && let Some(list) = state.messages.get_mut(ch)
            {
                list.retain(|m| m.id != id);
            }
        }
        "MESSAGE_DELETE_BULK" => {
            if let (Some(ch), Some(ids)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("ids").and_then(Value::as_array),
            ) && let Some(list) = state.messages.get_mut(ch)
            {
                list.retain(|m| !ids.iter().any(|x| x.as_str() == Some(m.id.as_str())));
            }
        }
        _ => {}
    });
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
        "messages" => with_state(|s| {
            let limit: usize = arg2.parse().ok().unwrap_or(MAX_MESSAGES_PER_CHANNEL);
            let Some(list) = s.messages.get(arg1) else {
                return "[]".to_owned();
            };
            let skip = list.len().saturating_sub(limit);
            join_json_array(list.iter().skip(skip).map(|m| m.json.as_ref()))
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "message" => with_state(|s| {
            s.messages
                .get(arg1)
                .and_then(|list| list.iter().find(|m| m.id == arg2))
                .map_or("null", |m| m.json.as_ref())
                .to_owned()
        })
        .unwrap_or_else(|| "null".to_owned()),
        _ => "null".to_owned(),
    }
}

/// Convenience JSON Value query helper (used by tests and Rust callers).
#[allow(dead_code)]
pub fn query(op: &str, arg1: &str, arg2: &str) -> Value {
    serde_json::from_str(&query_json(op, arg1, arg2)).unwrap_or(Value::Null)
}

/// The raw `author.id` text of a cached message, without parsing its JSON.
pub fn message_author(channel_id: &str, message_id: &str) -> Option<String> {
    with_state(|s| {
        s.messages
            .get(channel_id)?
            .iter()
            .find(|m| m.id == message_id)?
            .author_id
            .as_deref()
            .map(str::to_owned)
    })
    .flatten()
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

/// Passively hydrate an active channel's metadata, parent guild, and recent messages via
/// Phoenix's native REST client when opened from local SQLite cache without gateway history.
pub fn hydrate_channel_async(channel_id: u64) {
    #[cfg(test)]
    {
        let _ = channel_id;
    }
    #[cfg(not(test))]
    {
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
                if let Ok(resp) = res
                    && (200..300).contains(&resp.status)
                {
                    record_message_page(&resp.text);
                }
            });
        }
    }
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
        if !segments.is_empty() {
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
    let mut updated = false;
    with_state_mut(|state| {
        if let Some(list) = state.messages.get_mut(channel_id)
            && let Some(existing) = list.iter_mut().find(|m| m.id == message_id)
            && let Ok(mut parsed) = serde_json::from_str::<Value>(&existing.json)
            && let (Some(dst), Some(src)) = (parsed.as_object_mut(), patch.as_object())
        {
            for (k, v) in src {
                if !k.starts_with("__equicord") {
                    dst.insert(k.clone(), v.clone());
                }
            }
            existing.set(&parsed);
            updated = true;
        }
    });
    let mut override_changed = false;
    if let Ok(mid) = message_id.parse::<u64>()
        && mid != 0
        && let Ok(mut guard) = MESSAGE_OVERRIDES.write()
    {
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
            if cache.order.len() > MAX_MESSAGE_OVERRIDES * 2 {
                let map_ref = &cache.map;
                cache.order.retain(|k| map_ref.contains_key(k));
            }
        }
        let entry = cache.map.entry(mid).or_default();
        let mut touched = false;
        if let Some(hidden) = patch.get("__equicordHidden").and_then(Value::as_bool) {
            entry.hidden = hidden;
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
            entry.hide_media = hide_media;
            touched = true;
        } else if patch
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
            && patch.get("embeds").and_then(Value::as_array).is_some_and(Vec::is_empty)
        {
            entry.hide_media = true;
            touched = true;
        } else if patch
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        {
            entry.hide_media = false;
            touched = true;
        }
        if let Some(content) = patch.get("content").and_then(Value::as_str) {
            entry.content = Some(content.to_owned());
            touched = true;
        }
        if let Some(embeds) = patch.get("embeds").and_then(Value::as_array) {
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
            cache.map.remove(&mid);
        }
        if touched {
            updated = true;
            override_changed = true;
        }
    }
    #[cfg(all(target_arch = "aarch64", not(test)))]
    if override_changed {
        let _ = crate::plugin_api::notifications::on_app(crate::components::gpui::Gpui::notify_current_view);
    }
    #[cfg(not(all(target_arch = "aarch64", not(test))))]
    let _ = override_changed;
    updated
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
