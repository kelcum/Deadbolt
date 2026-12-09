use std::collections::{BTreeSet, HashMap, VecDeque};
use std::str::FromStr;
use std::time::{Duration, Instant};

use discord_types::shared::channel::ChannelType;
use discord_types::shared::gateway::*;
use discord_types::shared::ids::{
    ChannelId, ChannelMarker, GuildId, GuildMarker, Id, MessageId, MessageMarker, RoleId, RoleMarker, UserId,
    UserMarker,
};
use discord_types::shared::permissions::{OverwriteType, Permissions};
use discord_types::shared::relationship::RelationshipType;
use serde_json::{json, Map, Value};

use super::permissions::{self, Overwrite};

pub const MESSAGES_PER_CHANNEL: usize = 50;
pub const CHANNELS_WITH_MESSAGES: usize = 100;
pub const TYPING_LASTS: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Guild {
    data: Map<String, Value>,
    roles: HashMap<RoleId, Value>,
    members: HashMap<UserId, Value>,
    channels: BTreeSet<ChannelId>,
}

#[derive(Default)]
pub struct State {
    me: Option<UserId>,
    users: HashMap<UserId, Value>,
    guilds: HashMap<GuildId, Guild>,
    channels: HashMap<ChannelId, Value>,
    private: BTreeSet<ChannelId>,
    relationships: HashMap<UserId, Value>,
    presences: HashMap<UserId, Value>,
    voice: HashMap<UserId, Value>,
    messages: HashMap<ChannelId, VecDeque<Value>>,
    recent: VecDeque<ChannelId>,
    typing: HashMap<ChannelId, Vec<(UserId, Instant)>>,
    guild_settings: HashMap<Option<GuildId>, Value>,
    read_states: HashMap<ChannelId, Value>,
}

#[derive(Clone, Copy)]
pub struct Now {
    pub instant: Instant,
    pub unix_ms: i64,
}

impl Now {
    pub fn current() -> Now {
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        Now {
            instant: Instant::now(),
            unix_ms,
        }
    }
}

fn id<M>(value: &Value) -> Option<Id<M>> {
    value.as_str()?.parse().ok()
}

fn list(value: &mut Value) -> Vec<Value> {
    match value.take() {
        Value::Array(items) => items,
        _ => Vec::new(),
    }
}

fn entries(value: &mut Value) -> Vec<Value> {
    if value.is_object() {
        return list(&mut value["entries"]);
    }
    list(value)
}

fn merge(into: &mut Value, from: Value) {
    match (into.as_object_mut(), from) {
        (Some(into), Value::Object(from)) => into.extend(from),
        (_, from) => *into = from,
    }
}

fn channel_type(channel: &Value) -> Option<ChannelType> {
    u8::try_from(channel["type"].as_u64()?).ok()?.try_into().ok()
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146097 + of_cycle - 719468
}

pub fn unix_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b' ') {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut rest = &text[19..];
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        millis = fraction[..digits.min(3)].parse::<i64>().ok()? * 10i64.pow(3 - digits.min(3) as u32);
        rest = &fraction[digits..];
    }
    let offset = match rest.as_bytes() {
        [] | [b'Z'] => 0,
        [sign @ (b'+' | b'-'), ..] if rest.len() == 6 && rest.as_bytes()[3] == b':' => {
            let minutes = number(text.len() - 5..text.len() - 3)? * 60 + number(text.len() - 2..text.len())?;
            if *sign == b'+' {
                minutes
            } else {
                -minutes
            }
        }
        _ => return None,
    };
    let seconds = days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second - offset * 60;
    Some(seconds * 1000 + millis)
}

// A partial guild in READY only has what changed since the version Phoenix
// cached. Fills in what the cache has, before the changes are applied, and the
// guild counts as full from then on. Returns how many partial guilds were
// filled and how many were not in the cache.
pub fn fill_partial(ready: &mut Value, mut cached: impl FnMut(GuildId) -> Option<Value>) -> (usize, usize) {
    let (mut filled, mut missing) = (0, 0);
    for guild in ready["guilds"].as_array_mut().into_iter().flatten() {
        let Some(id) = id(&guild["id"]).filter(|_| guild["data_mode"] == "partial") else {
            continue;
        };
        let Some(mut cache) = cached(id) else {
            missing += 1;
            continue;
        };
        filled += 1;
        for key in ["properties", "roles", "emojis", "stickers", "member_count"] {
            if guild[key].is_null() && !cache[key].is_null() {
                guild[key] = cache[key].take();
            }
        }
        for key in ["channels", "members"] {
            let own = list(&mut guild[key]);
            guild[key] = Value::Array(list(&mut cache[key]).into_iter().chain(own).collect());
        }
        guild["data_mode"] = json!("full");
    }
    (filled, missing)
}

fn muted(settings: &Value, now: Now) -> bool {
    if settings["muted"] != true {
        return false;
    }
    settings["mute_config"]["end_time"]
        .as_str()
        .and_then(unix_ms)
        .is_none_or(|end| end > now.unix_ms)
}

impl State {
    pub fn apply(&mut self, event: &str, mut data: Value, now: Now) {
        match event {
            READY => self.ready(data),
            READY_SUPPLEMENTAL => self.ready_supplemental(data),
            GUILD_CREATE => self.put_guild(data),
            GUILD_UPDATE => {
                if let Some(guild) = id(&data["id"]) {
                    self.put_guild_fields(guild, data, false);
                }
            }
            GUILD_DELETE => self.delete_guild(&data),
            CHANNEL_CREATE | CHANNEL_UPDATE | THREAD_CREATE | THREAD_UPDATE => self.put_channel(data, None),
            CHANNEL_DELETE | THREAD_DELETE => {
                if let Some(channel) = id(&data["id"]) {
                    self.delete_channel(channel);
                }
            }
            THREAD_LIST_SYNC => {
                let guild = id(&data["guild_id"]);
                for thread in list(&mut data["threads"]) {
                    self.put_channel(thread, guild);
                }
            }
            CHANNEL_RECIPIENT_ADD | CHANNEL_RECIPIENT_REMOVE => self.recipient(event, data),
            GUILD_MEMBER_ADD | GUILD_MEMBER_UPDATE => {
                if let Some(guild) = id(&data["guild_id"]) {
                    self.put_member(guild, data);
                }
            }
            GUILD_MEMBER_REMOVE => {
                if let (Some(guild), Some(user)) = (id(&data["guild_id"]), id::<UserMarker>(&data["user"]["id"])) {
                    if let Some(guild) = self.guilds.get_mut(&guild) {
                        guild.members.remove(&user);
                    }
                }
            }
            GUILD_MEMBERS_CHUNK => {
                let Some(guild) = id(&data["guild_id"]) else {
                    return;
                };
                for member in list(&mut data["members"]) {
                    self.put_member(guild, member);
                }
                for presence in list(&mut data["presences"]) {
                    self.put_presence(presence);
                }
            }
            GUILD_MEMBER_LIST_UPDATE => self.member_list(data),
            GUILD_ROLE_CREATE | GUILD_ROLE_UPDATE => {
                let (Some(guild), Some(role)) = (id(&data["guild_id"]), id(&data["role"]["id"])) else {
                    return;
                };
                self.guilds
                    .entry(guild)
                    .or_default()
                    .roles
                    .insert(role, data["role"].take());
            }
            GUILD_ROLE_DELETE => {
                if let (Some(guild), Some(role)) = (id(&data["guild_id"]), id::<RoleMarker>(&data["role_id"])) {
                    if let Some(guild) = self.guilds.get_mut(&guild) {
                        guild.roles.remove(&role);
                    }
                }
            }
            PRESENCE_UPDATE => self.put_presence(data),
            VOICE_STATE_UPDATE => self.put_voice_state(data, None),
            RELATIONSHIP_ADD | RELATIONSHIP_UPDATE => self.put_relationship(data),
            RELATIONSHIP_REMOVE => {
                if let Some(user) = id(&data["id"]) {
                    self.relationships.remove(&user);
                }
            }
            USER_UPDATE => {
                self.put_user(data);
            }
            USER_GUILD_SETTINGS_UPDATE => {
                self.guild_settings.insert(id(&data["guild_id"]), data);
            }
            TYPING_START => {
                if let (Some(channel), Some(user)) = (id(&data["channel_id"]), id(&data["user_id"])) {
                    if let Some(guild) = id(&data["guild_id"]) {
                        let member = data["member"].take();
                        if member.is_object() {
                            self.put_member(guild, member);
                        }
                    }
                    let typing = self.typing.entry(channel).or_default();
                    typing.retain(|&(other, at)| other != user && now.instant.duration_since(at) < TYPING_LASTS);
                    typing.push((user, now.instant));
                }
            }
            MESSAGE_CREATE => self.message_create(data),
            MESSAGE_UPDATE => {
                if let Some(message) = self.cached_message(&data) {
                    merge(message, data);
                }
            }
            MESSAGE_DELETE => {
                if let (Some(channel), Some(message)) = (id(&data["channel_id"]), id::<MessageMarker>(&data["id"])) {
                    self.delete_messages(channel, &[message]);
                }
            }
            MESSAGE_DELETE_BULK => {
                let ids: Vec<MessageId> = data["ids"].as_array().into_iter().flatten().filter_map(id).collect();
                if let Some(channel) = id(&data["channel_id"]) {
                    self.delete_messages(channel, &ids);
                }
            }
            MESSAGE_REACTION_ADD | MESSAGE_REACTION_REMOVE => self.reaction(event == MESSAGE_REACTION_ADD, data),
            MESSAGE_ACK => {
                if let Some(channel) = id(&data["channel_id"]) {
                    let state = self
                        .read_states
                        .entry(channel)
                        .or_insert_with(|| json!({ "id": channel.to_string() }));
                    state["last_message_id"] = data["message_id"].take();
                    state["mention_count"] = json!(0);
                }
            }
            _ => {}
        }
    }

    fn ready(&mut self, mut data: Value) {
        *self = State::default();
        self.me = self.put_user(data["user"].take());
        for user in list(&mut data["users"]) {
            self.put_user(user);
        }
        let mut merged = list(&mut data["merged_members"]).into_iter();
        for guild in list(&mut data["guilds"]) {
            let id = id(&guild["id"]);
            self.put_guild(guild);
            for member in merged.next().as_mut().map(list).unwrap_or_default() {
                if let Some(id) = id {
                    self.put_member(id, member);
                }
            }
        }
        for channel in list(&mut data["private_channels"]) {
            self.put_channel(channel, None);
        }
        for relationship in list(&mut data["relationships"]) {
            self.put_relationship(relationship);
        }
        for presence in list(&mut data["presences"]) {
            self.put_presence(presence);
        }
        for settings in entries(&mut data["user_guild_settings"]) {
            self.guild_settings.insert(id(&settings["guild_id"]), settings);
        }
        for state in entries(&mut data["read_state"]) {
            let kind = state["read_state_type"].as_u64().unwrap_or(0);
            if let (0, Some(channel)) = (kind, id(&state["id"])) {
                self.read_states.insert(channel, state);
            }
        }
    }

    fn ready_supplemental(&mut self, mut data: Value) {
        let guilds: Vec<Option<GuildId>> = list(&mut data["guilds"])
            .into_iter()
            .map(|mut guild| {
                let id = id(&guild["id"]);
                for state in list(&mut guild["voice_states"]) {
                    self.put_voice_state(state, id);
                }
                id
            })
            .collect();
        let presences = &mut data["merged_presences"];
        for presence in list(&mut presences["friends"]) {
            self.put_presence(presence);
        }
        for mut presences in list(&mut presences["guilds"]) {
            for presence in list(&mut presences) {
                self.put_presence(presence);
            }
        }
        for (guild, mut members) in guilds.iter().zip(list(&mut data["merged_members"])) {
            for member in list(&mut members) {
                if let Some(guild) = guild {
                    self.put_member(*guild, member);
                }
            }
        }
        for channel in list(&mut data["lazy_private_channels"]) {
            self.put_channel(channel, None);
        }
    }

    fn put_user(&mut self, user: Value) -> Option<UserId> {
        let id = id(&user["id"])?;
        match self.users.get_mut(&id) {
            Some(known) => merge(known, user),
            None => {
                self.users.insert(id, user);
            }
        }
        Some(id)
    }

    fn put_guild(&mut self, mut guild: Value) {
        let Some(id) = id(&guild["id"]) else {
            return;
        };
        if guild["unavailable"] == true {
            self.guilds
                .entry(id)
                .or_default()
                .data
                .insert("unavailable".to_owned(), json!(true));
            return;
        }
        let full = guild["data_mode"] != "partial";
        let channels = list(&mut guild["channels"]);
        let threads = list(&mut guild["threads"]);
        let roles = list(&mut guild["roles"]);
        let members = list(&mut guild["members"]);
        let presences = list(&mut guild["presences"]);
        let voice_states = list(&mut guild["voice_states"]);
        let channel_updates = list(&mut guild["channel_updates"]);
        let mut updates = guild
            .as_object_mut()
            .and_then(|fields| fields.remove("partial_updates"))
            .unwrap_or_default();
        if full {
            if let Some(old) = self.guilds.remove(&id) {
                for channel in old.channels {
                    self.channels.remove(&channel);
                }
            }
        }
        self.put_guild_fields(id, guild, full);
        if updates["properties"].is_object() {
            self.put_guild_fields(id, json!({ "properties": updates["properties"].take() }), false);
        }
        for channel in channels
            .into_iter()
            .chain(threads)
            .chain(list(&mut updates["channels"]))
            .chain(channel_updates)
        {
            self.put_channel(channel, Some(id));
        }
        for channel in updates["deleted_channel_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(self::id)
        {
            self.delete_channel(channel);
        }
        for role in roles.into_iter().chain(list(&mut updates["roles"])) {
            if let Some(role_id) = self::id(&role["id"]) {
                self.guilds.entry(id).or_default().roles.insert(role_id, role);
            }
        }
        if let Some(guild) = self.guilds.get_mut(&id) {
            for role in updates["deleted_role_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(self::id)
            {
                guild.roles.remove(&role);
            }
        }
        for member in members {
            self.put_member(id, member);
        }
        for presence in presences {
            self.put_presence(presence);
        }
        for state in voice_states {
            self.put_voice_state(state, Some(id));
        }
    }

    fn put_guild_fields(&mut self, id: GuildId, guild: Value, replace: bool) {
        let Value::Object(mut fields) = guild else {
            return;
        };
        if let Some(Value::Object(properties)) = fields.remove("properties") {
            fields.extend(properties);
        }
        for key in [
            "channels",
            "threads",
            "roles",
            "members",
            "presences",
            "voice_states",
            "channel_updates",
            "data_mode",
            "partial_updates",
            "guild_scheduled_events",
            "stage_instances",
        ] {
            fields.remove(key);
        }
        let data = &mut self.guilds.entry(id).or_default().data;
        if replace {
            data.clear();
        }
        data.extend(fields);
        data.remove("unavailable");
    }

    fn delete_guild(&mut self, data: &Value) {
        let Some(id) = id(&data["id"]) else {
            return;
        };
        if data["unavailable"] == true {
            self.guilds
                .entry(id)
                .or_default()
                .data
                .insert("unavailable".to_owned(), json!(true));
            return;
        }
        if let Some(guild) = self.guilds.remove(&id) {
            for channel in guild.channels {
                self.channels.remove(&channel);
            }
        }
        self.voice.retain(|_, state| self::id(&state["guild_id"]) != Some(id));
    }

    fn put_channel(&mut self, mut channel: Value, guild: Option<GuildId>) {
        let Some(id) = id(&channel["id"]) else {
            return;
        };
        if let (Some(guild), Some(fields)) = (guild, channel.as_object_mut()) {
            fields
                .entry("guild_id")
                .or_insert_with(|| Value::from(guild.to_string()));
        }
        let recipients = list(&mut channel["recipients"]);
        if !recipients.is_empty() {
            let ids: Vec<Value> = recipients
                .into_iter()
                .filter_map(|user| self.put_user(user))
                .map(|user| Value::from(user.to_string()))
                .collect();
            channel["recipient_ids"] = Value::Array(ids);
        }
        if let Some(fields) = channel.as_object_mut() {
            fields.remove("recipients");
        }
        match self::id::<GuildMarker>(&channel["guild_id"]) {
            Some(guild) => {
                self.guilds.entry(guild).or_default().channels.insert(id);
            }
            None => {
                self.private.insert(id);
            }
        }
        match self.channels.get_mut(&id) {
            Some(known) => merge(known, channel),
            None => {
                self.channels.insert(id, channel);
            }
        }
    }

    fn delete_channel(&mut self, id: ChannelId) {
        if let Some(channel) = self.channels.remove(&id) {
            if let Some(guild) = self::id(&channel["guild_id"]).and_then(|guild| self.guilds.get_mut(&guild)) {
                guild.channels.remove(&id);
            }
        }
        self.private.remove(&id);
        self.messages.remove(&id);
        self.recent.retain(|other| *other != id);
        self.typing.remove(&id);
    }

    fn recipient(&mut self, event: &str, mut data: Value) {
        let (Some(channel), Some(user)) = (
            id::<ChannelMarker>(&data["channel_id"]),
            self.put_user(data["user"].take()),
        ) else {
            return;
        };
        let Some(ids) = self
            .channels
            .get_mut(&channel)
            .and_then(|channel| channel["recipient_ids"].as_array_mut())
        else {
            return;
        };
        let text = Value::from(user.to_string());
        ids.retain(|other| *other != text);
        if event == CHANNEL_RECIPIENT_ADD {
            ids.push(text);
        }
    }

    fn put_member(&mut self, guild: GuildId, mut member: Value) {
        let user = member["user"].take();
        let Some(user) = self.put_user(user).or_else(|| id(&member["user_id"])) else {
            return;
        };
        let mut presence = member["presence"].take();
        let Some(fields) = member.as_object_mut() else {
            return;
        };
        for key in ["user", "presence", "guild_id"] {
            fields.remove(key);
        }
        fields.insert("user_id".to_owned(), Value::from(user.to_string()));
        if let Some(fields) = presence.as_object_mut() {
            fields.insert("user_id".to_owned(), Value::from(user.to_string()));
            self.put_presence(presence);
        }
        let members = &mut self.guilds.entry(guild).or_default().members;
        match members.get_mut(&user) {
            Some(known) => merge(known, member),
            None => {
                members.insert(user, member);
            }
        }
    }

    fn member_list(&mut self, mut data: Value) {
        let Some(guild) = id(&data["guild_id"]) else {
            return;
        };
        for mut op in list(&mut data["ops"]) {
            let items = match op["items"].is_array() {
                true => list(&mut op["items"]),
                false => vec![op["item"].take()],
            };
            for mut item in items {
                let member = item["member"].take();
                if member.is_object() {
                    self.put_member(guild, member);
                }
            }
        }
    }

    fn put_presence(&mut self, mut presence: Value) {
        let user = presence["user"].take();
        let id = match user["username"].is_string() {
            true => self.put_user(user),
            false => id(&user["id"]),
        };
        let Some(id) = id.or_else(|| self::id(&presence["user_id"])) else {
            return;
        };
        let Some(fields) = presence.as_object_mut() else {
            return;
        };
        for key in ["user", "guild_id", "roles", "nick", "premium_since"] {
            fields.remove(key);
        }
        fields.insert("user_id".to_owned(), Value::from(id.to_string()));
        if fields.get("status").and_then(Value::as_str) == Some("offline") {
            self.presences.remove(&id);
            return;
        }
        self.presences.insert(id, presence);
    }

    fn put_voice_state(&mut self, mut state: Value, guild: Option<GuildId>) {
        let Some(user) = id(&state["user_id"]) else {
            return;
        };
        if let (Some(guild), Some(fields)) = (guild, state.as_object_mut()) {
            fields
                .entry("guild_id")
                .or_insert_with(|| Value::from(guild.to_string()));
        }
        let member = state["member"].take();
        if let (Some(guild), true) = (id(&state["guild_id"]), member.is_object()) {
            self.put_member(guild, member);
        }
        if let Some(fields) = state.as_object_mut() {
            fields.remove("member");
        }
        if state["channel_id"].is_string() {
            self.voice.insert(user, state);
        } else {
            self.voice.remove(&user);
        }
    }

    fn put_relationship(&mut self, mut relationship: Value) {
        let user = relationship["user"].take();
        let Some(id) = self.put_user(user).or_else(|| id(&relationship["id"])) else {
            return;
        };
        if let Some(fields) = relationship.as_object_mut() {
            fields.remove("user");
            fields.remove("user_id");
            fields.insert("id".to_owned(), Value::from(id.to_string()));
        }
        self.relationships.insert(id, relationship);
    }

    fn message_create(&mut self, mut message: Value) {
        let (Some(channel), Some(id)) = (
            self::id::<ChannelMarker>(&message["channel_id"]),
            self::id::<MessageMarker>(&message["id"]),
        ) else {
            return;
        };
        let author = match message["webhook_id"].is_null() {
            true => self.put_user(message["author"].clone()),
            false => None,
        };
        if let (Some(guild), Some(author)) = (self::id(&message["guild_id"]), author) {
            let mut member = message["member"].clone();
            if member.is_object() {
                member["user_id"] = Value::from(author.to_string());
                self.put_member(guild, member);
            }
        }
        if let Some(known) = self.channels.get_mut(&channel) {
            known["last_message_id"] = Value::from(id.to_string());
        }
        if let (Some(author), Some(typing)) = (author, self.typing.get_mut(&channel)) {
            typing.retain(|&(user, _)| user != author);
        }
        if author.is_some() && author == self.me {
            let state = self
                .read_states
                .entry(channel)
                .or_insert_with(|| json!({ "id": channel.to_string() }));
            state["last_message_id"] = Value::from(id.to_string());
            state["mention_count"] = json!(0);
        } else if message["mentions"].as_array().is_some_and(|mentions| {
            mentions
                .iter()
                .any(|user| self.me.is_some() && self::id(&user["id"]) == self.me)
        }) {
            if let Some(state) = self.read_states.get_mut(&channel) {
                state["mention_count"] = json!(state["mention_count"].as_u64().unwrap_or(0) + 1);
            }
        }
        if let Some(fields) = message.as_object_mut() {
            fields.remove("member");
        }
        self.recent.retain(|other| *other != channel);
        self.recent.push_back(channel);
        while self.recent.len() > CHANNELS_WITH_MESSAGES {
            if let Some(oldest) = self.recent.pop_front() {
                self.messages.remove(&oldest);
            }
        }
        let messages = self.messages.entry(channel).or_default();
        messages.retain(|other| self::id::<MessageMarker>(&other["id"]) != Some(id));
        messages.push_back(message);
        while messages.len() > MESSAGES_PER_CHANNEL {
            messages.pop_front();
        }
    }

    fn cached_message(&mut self, data: &Value) -> Option<&mut Value> {
        let channel = id::<ChannelMarker>(&data["channel_id"])?;
        let message = id::<MessageMarker>(&data["id"]).or_else(|| id(&data["message_id"]))?;
        self.messages
            .get_mut(&channel)?
            .iter_mut()
            .find(|other| id::<MessageMarker>(&other["id"]) == Some(message))
    }

    fn delete_messages(&mut self, channel: ChannelId, ids: &[MessageId]) {
        if let Some(messages) = self.messages.get_mut(&channel) {
            messages
                .retain(|message| id::<MessageMarker>(&message["id"]).is_none_or(|message| !ids.contains(&message)));
        }
    }

    fn reaction(&mut self, added: bool, mut data: Value) {
        let mine = id::<UserMarker>(&data["user_id"]).is_some_and(|user| Some(user) == self.me);
        let emoji = data["emoji"].take();
        let Some(message) = self.cached_message(&data) else {
            return;
        };
        let same = |other: &Value| match emoji["id"].as_str() {
            Some(id) => other["emoji"]["id"] == id,
            None => other["emoji"]["id"].is_null() && other["emoji"]["name"] == emoji["name"],
        };
        if !message["reactions"].is_array() {
            message["reactions"] = json!([]);
        }
        let Some(reactions) = message["reactions"].as_array_mut() else {
            return;
        };
        let at = match reactions.iter().position(same) {
            Some(at) => at,
            None if added => {
                reactions.push(json!({ "emoji": emoji, "count": 0, "me": false }));
                reactions.len() - 1
            }
            None => return,
        };
        let count = reactions[at]["count"].as_u64().unwrap_or(0);
        let count = if added { count + 1 } else { count.saturating_sub(1) };
        if count == 0 {
            reactions.remove(at);
            return;
        }
        reactions[at]["count"] = json!(count);
        if mine {
            reactions[at]["me"] = json!(added);
        }
    }
}

impl State {
    pub fn current_user(&self) -> Option<Value> {
        self.users.get(&self.me?).cloned()
    }

    pub fn user(&self, id: UserId) -> Option<Value> {
        self.users.get(&id).cloned()
    }

    pub fn guild(&self, id: GuildId) -> Option<Value> {
        let guild = self.guilds.get(&id)?;
        let mut data = guild.data.clone();
        data.insert("id".to_owned(), Value::from(id.to_string()));
        Some(Value::Object(data))
    }

    pub fn guilds(&self) -> Vec<Value> {
        let mut ids: Vec<GuildId> = self.guilds.keys().copied().collect();
        ids.sort();
        ids.into_iter().filter_map(|id| self.guild(id)).collect()
    }

    pub fn channel(&self, id: ChannelId) -> Option<Value> {
        let mut channel = self.channels.get(&id)?.clone();
        let recipients: Option<Vec<Value>> = channel["recipient_ids"].as_array().map(|ids| {
            ids.iter()
                .filter_map(|user| Some(self.users.get(&self::id(user)?)?.clone()))
                .collect()
        });
        if let Some(recipients) = recipients {
            channel["recipients"] = Value::Array(recipients);
        }
        Some(channel)
    }

    pub fn guild_channels(&self, guild: GuildId) -> Vec<Value> {
        self.guilds
            .get(&guild)
            .into_iter()
            .flat_map(|guild| guild.channels.iter())
            .filter_map(|id| self.channel(*id))
            .collect()
    }

    pub fn private_channels(&self) -> Vec<Value> {
        let mut channels: Vec<Value> = self.private.iter().filter_map(|id| self.channel(*id)).collect();
        let order = |channel: &Value| {
            id::<MessageMarker>(&channel["last_message_id"])
                .or_else(|| id(&channel["id"]))
                .map_or(0, Id::get)
        };
        channels.sort_by_key(|channel| std::cmp::Reverse(order(channel)));
        channels
    }

    pub fn dm_channel(&self, user: UserId) -> Option<ChannelId> {
        let text = Value::from(user.to_string());
        self.private.iter().copied().find(|id| {
            self.channels.get(id).is_some_and(|channel| {
                channel_type(channel) == Some(ChannelType::Dm)
                    && channel["recipient_ids"]
                        .as_array()
                        .is_some_and(|ids| ids == std::slice::from_ref(&text))
            })
        })
    }

    pub fn member(&self, guild: GuildId, user: UserId) -> Option<Value> {
        let mut member = self.guilds.get(&guild)?.members.get(&user)?.clone();
        member["user"] = self
            .users
            .get(&user)
            .cloned()
            .unwrap_or_else(|| json!({ "id": user.to_string() }));
        if let Some(fields) = member.as_object_mut() {
            fields.remove("user_id");
        }
        Some(member)
    }

    pub fn members(&self, guild: GuildId) -> Vec<Value> {
        let Some(known) = self.guilds.get(&guild) else {
            return Vec::new();
        };
        let mut ids: Vec<UserId> = known.members.keys().copied().collect();
        ids.sort();
        ids.into_iter().filter_map(|user| self.member(guild, user)).collect()
    }

    pub fn role(&self, guild: GuildId, role: RoleId) -> Option<Value> {
        self.guilds.get(&guild)?.roles.get(&role).cloned()
    }

    pub fn roles(&self, guild: GuildId) -> Vec<Value> {
        let mut roles: Vec<Value> = self
            .guilds
            .get(&guild)
            .into_iter()
            .flat_map(|guild| guild.roles.values().cloned())
            .collect();
        roles.sort_by_key(|role| {
            (
                std::cmp::Reverse(role["position"].as_i64().unwrap_or(0)),
                id::<RoleMarker>(&role["id"]).map_or(0, Id::get),
            )
        });
        roles
    }

    pub fn relationship(&self, user: UserId) -> Option<Value> {
        let mut relationship = self.relationships.get(&user)?.clone();
        if let Some(known) = self.users.get(&user) {
            relationship["user"] = known.clone();
        }
        Some(relationship)
    }

    pub fn relationships(&self) -> Vec<Value> {
        let mut ids: Vec<UserId> = self.relationships.keys().copied().collect();
        ids.sort();
        ids.into_iter().filter_map(|user| self.relationship(user)).collect()
    }

    pub fn relationship_is(&self, user: UserId, kind: RelationshipType) -> bool {
        self.relationships
            .get(&user)
            .and_then(|relationship| relationship["type"].as_u64())
            == Some(u8::from(kind).into())
    }

    pub fn presence(&self, user: UserId) -> Option<Value> {
        self.presences.get(&user).cloned()
    }

    pub fn voice_state(&self, user: UserId) -> Option<Value> {
        self.voice.get(&user).cloned()
    }

    pub fn voice_states(&self, field: &str, id: u64) -> Vec<Value> {
        let text = Value::from(id.to_string());
        let mut states: Vec<&Value> = self.voice.values().filter(|state| state[field] == text).collect();
        states.sort_by_key(|state| self::id::<UserMarker>(&state["user_id"]).map_or(0, Id::get));
        states.into_iter().cloned().collect()
    }

    pub fn messages(&self, channel: ChannelId) -> Vec<Value> {
        self.messages
            .get(&channel)
            .map(|messages| messages.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn message(&self, channel: ChannelId, message: MessageId) -> Option<Value> {
        self.messages
            .get(&channel)?
            .iter()
            .find(|other| id::<MessageMarker>(&other["id"]) == Some(message))
            .cloned()
    }

    pub fn typing_users(&self, channel: ChannelId, now: Now) -> Vec<UserId> {
        self.typing
            .get(&channel)
            .into_iter()
            .flatten()
            .filter(|(_, at)| now.instant.duration_since(*at) < TYPING_LASTS)
            .map(|&(user, _)| user)
            .collect()
    }

    pub fn guild_settings(&self, guild: Option<GuildId>) -> Option<Value> {
        self.guild_settings.get(&guild).cloned()
    }

    pub fn guild_muted(&self, guild: Option<GuildId>, now: Now) -> bool {
        self.guild_settings
            .get(&guild)
            .is_some_and(|settings| muted(settings, now))
    }

    pub fn channel_muted(&self, channel: ChannelId, now: Now) -> bool {
        let Some(known) = self.channels.get(&channel) else {
            return false;
        };
        let text = Value::from(channel.to_string());
        self.guild_settings
            .get(&id(&known["guild_id"]))
            .and_then(|settings| settings["channel_overrides"].as_array())
            .and_then(|overrides| overrides.iter().find(|entry| entry["channel_id"] == text))
            .is_some_and(|entry| muted(entry, now))
    }

    pub fn muted(&self, channel: ChannelId, now: Now) -> bool {
        let Some(known) = self.channels.get(&channel) else {
            return false;
        };
        self.channel_muted(channel, now)
            || id(&known["parent_id"]).is_some_and(|parent| self.channel_muted(parent, now))
            || self.guild_muted(id(&known["guild_id"]), now)
    }

    pub fn read_state(&self, channel: ChannelId) -> Option<Value> {
        self.read_states.get(&channel).cloned()
    }

    pub fn has_unread(&self, channel: ChannelId) -> bool {
        let last = self
            .channels
            .get(&channel)
            .and_then(|known| id::<MessageMarker>(&known["last_message_id"]));
        let read = self
            .read_states
            .get(&channel)
            .and_then(|state| id::<MessageMarker>(&state["last_message_id"]));
        matches!((last, read), (Some(last), Some(read)) if last > read)
    }

    pub fn permissions(
        &self,
        guild: GuildId,
        channel: Option<ChannelId>,
        user: Option<UserId>,
        now: Now,
    ) -> Option<Permissions> {
        let user = user.or(self.me)?;
        let known = self.guilds.get(&guild)?;
        let member = known.members.get(&user)?;
        let roles: Vec<RoleId> = member["roles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(id)
            .collect();
        let role_permissions = |role: RoleId| {
            let bits = known.roles.get(&role)?["permissions"].as_str()?.parse().ok()?;
            Some(Permissions::from_bits_retain(bits))
        };
        let owner = id::<UserMarker>(&known.data["owner_id"]) == Some(user);
        let base = permissions::guild(guild, owner, &roles, role_permissions);
        let timed_out = member["communication_disabled_until"]
            .as_str()
            .and_then(unix_ms)
            .is_some_and(|until| until > now.unix_ms);
        let Some(channel) = channel else {
            return Some(permissions::restrict(base, timed_out, false));
        };
        let mut channel = self.channels.get(&channel)?;
        if channel_type(channel).is_some_and(ChannelType::is_thread) {
            channel = self.channels.get(&id(&channel["parent_id"])?)?;
        }
        let overwrites: Vec<Overwrite> = channel["permission_overwrites"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Overwrite::parse)
            .collect();
        let computed = permissions::channel(base, guild, user, &roles, &overwrites);
        Some(permissions::restrict(computed, timed_out, true))
    }

    pub fn channel_guild(&self, channel: ChannelId) -> Option<GuildId> {
        id(&self.channels.get(&channel)?["guild_id"])
    }
}

impl Overwrite {
    fn parse(value: &Value) -> Option<Overwrite> {
        let kind = match &value["type"] {
            Value::Number(number) => OverwriteType::try_from(u8::try_from(number.as_u64()?).ok()?).ok()?,
            Value::String(text) if text == "role" => OverwriteType::Role,
            Value::String(text) if text == "member" => OverwriteType::Member,
            _ => return None,
        };
        let bits = |field: &str| value[field].as_str().and_then(|text| u64::from_str(text).ok());
        Some(Overwrite {
            id: value["id"].as_str()?.parse().ok()?,
            kind,
            allow: Permissions::from_bits_retain(bits("allow").unwrap_or(0)),
            deny: Permissions::from_bits_retain(bits("deny").unwrap_or(0)),
        })
    }
}
