use std::time::{Duration, Instant};

use discord_types::shared::ids::{ChannelId, GuildId, MessageId, RoleId, UserId};
use discord_types::shared::permissions::Permissions;
use discord_types::shared::relationship::RelationshipType;
use serde_json::{json, Value};

use super::mirror::{fill_partial, unix_ms, Now, State, MESSAGES_PER_CHANNEL};

const THOROREN: UserId = UserId::new(848339671629299742);
const NOBODY: UserId = UserId::new(1);
const GUILD: GuildId = GuildId::new(100);
const GENERAL: ChannelId = ChannelId::new(110);
const CATEGORY: ChannelId = ChannelId::new(120);
const DM: ChannelId = ChannelId::new(130);
const THREAD: ChannelId = ChannelId::new(140);
const MODS: RoleId = RoleId::new(150);
const NOW_MS: i64 = 1796688000000;

fn now() -> Now {
    Now {
        instant: Instant::now(),
        unix_ms: NOW_MS,
    }
}

fn ready() -> Value {
    json!({
        "user": { "id": "848339671629299742", "username": "thororen", "global_name": "thororen" },
        "users": [{ "id": "1", "username": "nobody", "global_name": null }],
        "guilds": [{
            "id": "100",
            "data_mode": "full",
            "properties": { "name": "Test Guild", "owner_id": "1" },
            "channels": [
                { "id": "110", "type": 0, "name": "general", "parent_id": "120", "permission_overwrites": [
                    { "id": "100", "type": 0, "allow": "0", "deny": "2048" },
                    { "id": "150", "type": 0, "allow": "2048", "deny": "0" },
                ] },
                { "id": "120", "type": 4, "name": "text" },
            ],
            "threads": [{ "id": "140", "type": 11, "parent_id": "110", "name": "thread" }],
            "roles": [
                { "id": "100", "name": "@everyone", "position": 0, "permissions": "68608" },
                { "id": "150", "name": "mods", "position": 1, "permissions": "8192" },
            ],
        }],
        "merged_members": [[{ "user_id": "848339671629299742", "roles": [], "nick": "p" }]],
        "private_channels": [{ "id": "130", "type": 1, "recipient_ids": ["1"], "last_message_id": "135" }],
        "relationships": [{ "id": "1", "type": 1, "user_id": "1", "nickname": null }],
        "user_guild_settings": { "entries": [], "partial": false, "version": 1 },
        "read_state": { "entries": [
            { "id": "130", "last_message_id": "131", "mention_count": 0 },
            { "id": "100", "read_state_type": 1, "last_message_id": "0" },
        ], "partial": false, "version": 1 },
    })
}

fn state() -> State {
    let mut state = State::default();
    state.apply("READY", ready(), now());
    state
}

fn message(id: u64, channel: ChannelId, author: UserId) -> Value {
    json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": { "id": author.to_string(), "username": "author" },
        "content": "made up",
        "mentions": [],
    })
}

#[test]
fn ready_fills_users_guilds_channels_and_relationships() {
    let state = state();
    assert_eq!(state.current_user().unwrap()["username"], "thororen");
    assert_eq!(state.user(NOBODY).unwrap()["username"], "nobody");
    let guild = state.guild(GUILD).unwrap();
    assert_eq!(guild["name"], "Test Guild");
    assert_eq!(guild["id"], "100");
    assert!(guild.get("channels").is_none() && guild.get("properties").is_none());
    assert_eq!(state.guilds().len(), 1);
    assert_eq!(state.channel(GENERAL).unwrap()["guild_id"], "100");
    assert_eq!(state.channel(THREAD).unwrap()["guild_id"], "100");
    assert_eq!(state.guild_channels(GUILD).len(), 3);
    let dm = state.channel(DM).unwrap();
    assert_eq!(dm["recipients"][0]["username"], "nobody");
    assert_eq!(state.dm_channel(NOBODY), Some(DM));
    assert_eq!(state.dm_channel(THOROREN), None);
    assert_eq!(state.private_channels().len(), 1);
    assert!(state.relationship_is(NOBODY, RelationshipType::Friend));
    assert!(!state.relationship_is(NOBODY, RelationshipType::Blocked));
    assert_eq!(state.relationship(NOBODY).unwrap()["user"]["username"], "nobody");
    let member = state.member(GUILD, THOROREN).unwrap();
    assert_eq!(member["user"]["username"], "thororen");
    assert_eq!(member["nick"], "p");
    assert!(member.get("user_id").is_none());
    assert_eq!(state.roles(GUILD)[0]["name"], "mods");
    assert_eq!(state.role(GUILD, MODS).unwrap()["permissions"], "8192");
    assert_eq!(state.read_state(DM).unwrap()["last_message_id"], "131");
    assert!(state.read_state(ChannelId::new(100)).is_none());
}

#[test]
fn a_new_ready_starts_over() {
    let mut state = state();
    state.apply("READY", json!({ "user": { "id": "1", "username": "nobody" } }), now());
    assert_eq!(state.current_user().unwrap()["id"], "1");
    assert!(state.guild(GUILD).is_none());
    assert!(state.channel(DM).is_none());
}

#[test]
fn a_partial_guild_keeps_what_it_had_and_applies_the_updates() {
    let mut state = state();
    state.apply(
        "GUILD_CREATE",
        json!({
            "id": "100",
            "data_mode": "partial",
            "properties": { "name": "Renamed" },
            "partial_updates": {
                "channels": [{ "id": "160", "type": 0, "name": "new" }],
                "deleted_channel_ids": ["120"],
                "roles": [],
                "deleted_role_ids": ["150"],
            },
        }),
        now(),
    );
    let guild = state.guild(GUILD).unwrap();
    assert_eq!(guild["name"], "Renamed");
    assert_eq!(guild["owner_id"], "1");
    assert!(guild.get("partial_updates").is_none());
    assert!(state.channel(GENERAL).is_some());
    assert_eq!(state.channel(ChannelId::new(160)).unwrap()["guild_id"], "100");
    assert!(state.channel(CATEGORY).is_none());
    assert!(state.role(GUILD, MODS).is_none());
    assert_eq!(state.guild_channels(GUILD).len(), 3);
}

#[test]
fn a_full_guild_create_replaces_the_old_channels() {
    let mut state = state();
    state.apply(
        "GUILD_CREATE",
        json!({ "id": "100", "name": "Fresh", "channels": [{ "id": "160", "type": 0 }], "roles": [] }),
        now(),
    );
    assert!(state.channel(GENERAL).is_none());
    assert_eq!(state.guild_channels(GUILD).len(), 1);
    assert!(state.guild(GUILD).unwrap().get("owner_id").is_none());
    state.apply("GUILD_DELETE", json!({ "id": "100", "unavailable": true }), now());
    assert_eq!(state.guild(GUILD).unwrap()["unavailable"], true);
    state.apply("GUILD_DELETE", json!({ "id": "100" }), now());
    assert!(state.guild(GUILD).is_none());
    assert!(state.channel(ChannelId::new(160)).is_none());
}

#[test]
fn ready_supplemental_adds_presences_members_and_voice_states() {
    let mut state = state();
    state.apply(
        "READY_SUPPLEMENTAL",
        json!({
            "guilds": [{ "id": "100", "voice_states": [{ "user_id": "1", "channel_id": "110" }] }],
            "merged_presences": {
                "friends": [{ "user_id": "1", "status": "idle", "activities": [] }],
                "guilds": [[{ "user_id": "848339671629299742", "status": "dnd", "activities": [] }]],
            },
            "merged_members": [[{ "user_id": "1", "roles": ["150"] }]],
            "lazy_private_channels": [{ "id": "170", "type": 3, "recipient_ids": ["1"] }],
        }),
        now(),
    );
    assert_eq!(state.presence(NOBODY).unwrap()["status"], "idle");
    assert_eq!(state.presence(THOROREN).unwrap()["status"], "dnd");
    assert_eq!(state.member(GUILD, NOBODY).unwrap()["roles"], json!(["150"]));
    assert_eq!(state.voice_state(NOBODY).unwrap()["guild_id"], "100");
    assert_eq!(state.voice_states("channel_id", GENERAL.get()).len(), 1);
    assert_eq!(state.voice_states("guild_id", GUILD.get()).len(), 1);
    assert_eq!(state.private_channels().len(), 2);
}

#[test]
fn presence_voice_and_relationship_events_add_and_remove() {
    let mut state = state();
    let update = json!({ "user": { "id": "1" }, "guild_id": "100", "status": "online", "activities": [], "client_status": { "desktop": "online" } });
    state.apply("PRESENCE_UPDATE", update, now());
    let presence = state.presence(NOBODY).unwrap();
    assert_eq!(presence["client_status"]["desktop"], "online");
    assert_eq!(presence["user_id"], "1");
    assert_eq!(state.user(NOBODY).unwrap()["username"], "nobody");
    state.apply(
        "PRESENCE_UPDATE",
        json!({ "user": { "id": "1" }, "status": "offline" }),
        now(),
    );
    assert!(state.presence(NOBODY).is_none());
    state.apply("VOICE_STATE_UPDATE", json!({ "user_id": "1", "guild_id": "100", "channel_id": "110", "member": { "user": { "id": "1", "username": "nobody" }, "roles": [] } }), now());
    assert!(state.voice_state(NOBODY).unwrap().get("member").is_none());
    assert!(state.member(GUILD, NOBODY).is_some());
    state.apply(
        "VOICE_STATE_UPDATE",
        json!({ "user_id": "1", "guild_id": "100", "channel_id": null }),
        now(),
    );
    assert!(state.voice_state(NOBODY).is_none());
    state.apply(
        "RELATIONSHIP_ADD",
        json!({ "id": "2", "type": 2, "user": { "id": "2", "username": "blocked" } }),
        now(),
    );
    assert!(state.relationship_is(UserId::new(2), RelationshipType::Blocked));
    state.apply("RELATIONSHIP_REMOVE", json!({ "id": "2", "type": 2 }), now());
    assert!(state.relationship(UserId::new(2)).is_none());
}

#[test]
fn members_come_from_member_events_chunks_and_the_member_list() {
    let mut state = state();
    state.apply(
        "GUILD_MEMBER_ADD",
        json!({ "guild_id": "100", "user": { "id": "2", "username": "two" }, "roles": [] }),
        now(),
    );
    state.apply(
        "GUILD_MEMBER_UPDATE",
        json!({ "guild_id": "100", "user": { "id": "2", "username": "two" }, "nick": "renamed" }),
        now(),
    );
    let member = state.member(GUILD, UserId::new(2)).unwrap();
    assert_eq!(member["nick"], "renamed");
    assert_eq!(member["roles"], json!([]));
    assert!(member.get("guild_id").is_none());
    state.apply(
        "GUILD_MEMBER_REMOVE",
        json!({ "guild_id": "100", "user": { "id": "2" } }),
        now(),
    );
    assert!(state.member(GUILD, UserId::new(2)).is_none());
    state.apply(
        "GUILD_MEMBERS_CHUNK",
        json!({ "guild_id": "100", "members": [{ "user": { "id": "3", "username": "three" }, "roles": [] }], "presences": [{ "user": { "id": "3" }, "status": "online" }] }),
        now(),
    );
    assert!(state.member(GUILD, UserId::new(3)).is_some());
    assert_eq!(state.presence(UserId::new(3)).unwrap()["status"], "online");
    state.apply(
        "GUILD_MEMBER_LIST_UPDATE",
        json!({ "guild_id": "100", "ops": [
            { "op": "SYNC", "items": [{ "group": { "id": "online" } }, { "member": { "user": { "id": "4", "username": "four" }, "roles": [], "presence": { "status": "idle" } } }] },
            { "op": "UPDATE", "index": 1, "item": { "member": { "user": { "id": "5", "username": "five" }, "roles": [] } } },
        ] }),
        now(),
    );
    assert_eq!(state.member(GUILD, UserId::new(4)).unwrap()["user"]["username"], "four");
    assert_eq!(state.presence(UserId::new(4)).unwrap()["status"], "idle");
    assert!(state.member(GUILD, UserId::new(5)).is_some());
    assert_eq!(state.members(GUILD).len(), 4);
}

#[test]
fn channel_thread_and_role_events_keep_the_lists_current() {
    let mut state = state();
    state.apply(
        "CHANNEL_UPDATE",
        json!({ "id": "110", "type": 0, "guild_id": "100", "name": "renamed" }),
        now(),
    );
    assert_eq!(state.channel(GENERAL).unwrap()["name"], "renamed");
    state.apply(
        "CHANNEL_DELETE",
        json!({ "id": "120", "type": 4, "guild_id": "100" }),
        now(),
    );
    assert!(state.channel(CATEGORY).is_none());
    assert_eq!(state.guild_channels(GUILD).len(), 2);
    state.apply(
        "THREAD_LIST_SYNC",
        json!({ "guild_id": "100", "threads": [{ "id": "180", "type": 11, "parent_id": "110" }] }),
        now(),
    );
    assert_eq!(state.channel(ChannelId::new(180)).unwrap()["guild_id"], "100");
    state.apply(
        "GUILD_ROLE_CREATE",
        json!({ "guild_id": "100", "role": { "id": "190", "position": 5, "permissions": "0" } }),
        now(),
    );
    assert_eq!(state.roles(GUILD)[0]["id"], "190");
    state.apply(
        "GUILD_ROLE_DELETE",
        json!({ "guild_id": "100", "role_id": "190" }),
        now(),
    );
    assert!(state.role(GUILD, RoleId::new(190)).is_none());
    state.apply(
        "CHANNEL_RECIPIENT_ADD",
        json!({ "channel_id": "130", "user": { "id": "2", "username": "two" } }),
        now(),
    );
    assert_eq!(state.channel(DM).unwrap()["recipient_ids"], json!(["1", "2"]));
    state.apply(
        "CHANNEL_RECIPIENT_REMOVE",
        json!({ "channel_id": "130", "user": { "id": "1" } }),
        now(),
    );
    assert_eq!(state.channel(DM).unwrap()["recipient_ids"], json!(["2"]));
}

#[test]
fn messages_are_kept_per_channel_up_to_the_limit() {
    let mut state = state();
    for id in 1000..1000 + MESSAGES_PER_CHANNEL as u64 + 5 {
        state.apply("MESSAGE_CREATE", message(id, GENERAL, NOBODY), now());
    }
    let messages = state.messages(GENERAL);
    assert_eq!(messages.len(), MESSAGES_PER_CHANNEL);
    assert_eq!(messages[0]["id"], "1005");
    assert_eq!(
        state.channel(GENERAL).unwrap()["last_message_id"],
        (1004 + MESSAGES_PER_CHANNEL).to_string()
    );
    state.apply(
        "MESSAGE_UPDATE",
        json!({ "id": "1010", "channel_id": "110", "content": "edited" }),
        now(),
    );
    let edited = state.message(GENERAL, MessageId::new(1010)).unwrap();
    assert_eq!(edited["content"], "edited");
    assert_eq!(edited["author"]["id"], "1");
    state.apply("MESSAGE_DELETE", json!({ "id": "1010", "channel_id": "110" }), now());
    assert!(state.message(GENERAL, MessageId::new(1010)).is_none());
    state.apply(
        "MESSAGE_DELETE_BULK",
        json!({ "ids": ["1011", "1012"], "channel_id": "110" }),
        now(),
    );
    assert_eq!(state.messages(GENERAL).len(), MESSAGES_PER_CHANNEL - 3);
    assert!(state.message(DM, MessageId::new(1013)).is_none());
}

#[test]
fn the_oldest_written_channel_loses_its_messages_first() {
    let mut state = state();
    for channel in 0..super::mirror::CHANNELS_WITH_MESSAGES as u64 + 1 {
        state.apply(
            "MESSAGE_CREATE",
            message(5000 + channel, ChannelId::new(10_000 + channel), NOBODY),
            now(),
        );
    }
    assert!(state.messages(ChannelId::new(10_000)).is_empty());
    assert_eq!(state.messages(ChannelId::new(10_001)).len(), 1);
}

#[test]
fn reactions_count_up_and_down_and_mark_our_own() {
    let mut state = state();
    state.apply("MESSAGE_CREATE", message(2000, GENERAL, NOBODY), now());
    let reaction = |user: &str| json!({ "user_id": user, "channel_id": "110", "message_id": "2000", "emoji": { "id": null, "name": "x" } });
    state.apply("MESSAGE_REACTION_ADD", reaction("1"), now());
    state.apply("MESSAGE_REACTION_ADD", reaction("848339671629299742"), now());
    let reactions = state.message(GENERAL, MessageId::new(2000)).unwrap()["reactions"].clone();
    assert_eq!(
        reactions,
        json!([{ "emoji": { "id": null, "name": "x" }, "count": 2, "me": true }])
    );
    state.apply("MESSAGE_REACTION_REMOVE", reaction("848339671629299742"), now());
    state.apply("MESSAGE_REACTION_REMOVE", reaction("1"), now());
    assert_eq!(
        state.message(GENERAL, MessageId::new(2000)).unwrap()["reactions"],
        json!([])
    );
}

#[test]
fn typing_expires_and_ends_with_a_message() {
    let mut state = state();
    let start = now();
    state.apply("TYPING_START", json!({ "channel_id": "110", "user_id": "1", "guild_id": "100", "member": { "user": { "id": "1", "username": "nobody" }, "roles": [] } }), start);
    state.apply("TYPING_START", json!({ "channel_id": "110", "user_id": "2" }), start);
    assert_eq!(state.typing_users(GENERAL, start), [NOBODY, UserId::new(2)]);
    assert!(state.member(GUILD, NOBODY).is_some());
    let later = Now {
        instant: start.instant + Duration::from_secs(11),
        unix_ms: NOW_MS,
    };
    assert!(state.typing_users(GENERAL, later).is_empty());
    state.apply("MESSAGE_CREATE", message(3000, GENERAL, NOBODY), start);
    assert_eq!(state.typing_users(GENERAL, start), [UserId::new(2)]);
}

#[test]
fn reads_follow_acks_our_own_messages_and_mentions() {
    let mut state = state();
    assert!(state.has_unread(DM));
    state.apply(
        "MESSAGE_ACK",
        json!({ "channel_id": "130", "message_id": "135", "version": 2 }),
        now(),
    );
    assert!(!state.has_unread(DM));
    let mut mention = message(136, DM, NOBODY);
    mention["mentions"] = json!([{ "id": "848339671629299742" }]);
    state.apply("MESSAGE_CREATE", mention, now());
    assert!(state.has_unread(DM));
    assert_eq!(state.read_state(DM).unwrap()["mention_count"], 1);
    state.apply("MESSAGE_CREATE", message(137, DM, THOROREN), now());
    assert!(!state.has_unread(DM));
    assert_eq!(state.read_state(DM).unwrap()["mention_count"], 0);
}

#[test]
fn mutes_follow_the_guild_category_and_channel_with_their_end_time() {
    let mut state = state();
    assert!(!state.muted(GENERAL, now()));
    let settings = |muted: bool, end: Value, overrides: Value| json!({ "guild_id": "100", "muted": muted, "mute_config": { "end_time": end }, "channel_overrides": overrides });
    state.apply(
        "USER_GUILD_SETTINGS_UPDATE",
        settings(true, Value::Null, json!([])),
        now(),
    );
    assert!(state.guild_muted(Some(GUILD), now()));
    assert!(state.muted(GENERAL, now()));
    assert!(!state.channel_muted(GENERAL, now()));
    state.apply(
        "USER_GUILD_SETTINGS_UPDATE",
        settings(true, json!("2026-12-07T23:59:59.000000+00:00"), json!([])),
        now(),
    );
    assert!(!state.guild_muted(Some(GUILD), now()));
    let category = json!([{ "channel_id": "120", "muted": true, "mute_config": null }]);
    state.apply(
        "USER_GUILD_SETTINGS_UPDATE",
        settings(false, Value::Null, category),
        now(),
    );
    assert!(state.muted(GENERAL, now()));
    assert!(!state.channel_muted(GENERAL, now()));
    assert!(state.channel_muted(CATEGORY, now()));
    let channel =
        json!([{ "channel_id": "110", "muted": true, "mute_config": { "end_time": "2026-12-08T01:00:00Z" } }]);
    state.apply(
        "USER_GUILD_SETTINGS_UPDATE",
        settings(false, Value::Null, channel),
        now(),
    );
    assert!(state.channel_muted(GENERAL, now()));
    assert!(state.guild_settings(Some(GUILD)).is_some());
    assert!(state.guild_settings(None).is_none());
}

#[test]
fn permissions_use_the_roles_overwrites_and_the_thread_parent() {
    let mut state = state();
    let send = Permissions::SEND_MESSAGES;
    let general = state.permissions(GUILD, Some(GENERAL), None, now()).unwrap();
    assert_eq!(general, Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY);
    assert_eq!(state.permissions(GUILD, Some(THREAD), None, now()), Some(general));
    assert!(state.permissions(GUILD, None, None, now()).unwrap().contains(send));
    state.apply(
        "GUILD_MEMBER_UPDATE",
        json!({ "guild_id": "100", "user": { "id": "848339671629299742", "username": "thororen" }, "roles": ["150"] }),
        now(),
    );
    assert!(state
        .permissions(GUILD, Some(GENERAL), Some(THOROREN), now())
        .unwrap()
        .contains(send));
    assert_eq!(state.permissions(GUILD, Some(GENERAL), Some(NOBODY), now()), None);
    state.apply(
        "GUILD_MEMBER_ADD",
        json!({ "guild_id": "100", "user": { "id": "1", "username": "nobody" }, "roles": [] }),
        now(),
    );
    assert_eq!(
        state.permissions(GUILD, Some(GENERAL), Some(NOBODY), now()),
        Some(Permissions::all())
    );
    state.apply("GUILD_MEMBER_UPDATE", json!({ "guild_id": "100", "user": { "id": "848339671629299742" }, "communication_disabled_until": "2026-12-09T00:00:00+00:00" }), now());
    assert!(!state
        .permissions(GUILD, Some(GENERAL), Some(THOROREN), now())
        .unwrap()
        .contains(send));
    assert_eq!(state.permissions(GUILD, Some(ChannelId::new(9)), None, now()), None);
    assert_eq!(state.channel_guild(GENERAL), Some(GUILD));
    assert_eq!(state.channel_guild(DM), None);
}

#[test]
fn discord_timestamps_read_as_unix_milliseconds() {
    assert_eq!(unix_ms("2026-12-08T00:00:00+00:00"), Some(NOW_MS));
    assert_eq!(unix_ms("2026-12-08T00:00:00Z"), Some(NOW_MS));
    assert_eq!(unix_ms("2026-12-08T00:00:00.250000+00:00"), Some(NOW_MS + 250));
    assert_eq!(unix_ms("2026-12-08T02:00:00+02:00"), Some(NOW_MS));
    assert_eq!(unix_ms("2026-12-07T23:00:00-01:00"), Some(NOW_MS));
    assert_eq!(unix_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(unix_ms("2024-02-29T12:00:00Z"), Some(1709208000000));
    for broken in [
        "",
        "2026-12-08",
        "2026-13-08T00:00:00Z",
        "2026-12-08T00:00:00+0000",
        "2026-12-08T00:00:00.Z",
        "x026-12-08T00:00:00Z",
    ] {
        assert_eq!(unix_ms(broken), None, "{broken}");
    }
}

#[test]
fn a_partial_ready_guild_is_filled_from_the_cache_before_its_changes_apply() {
    let mut ready = json!({
        "user": { "id": "848339671629299742", "username": "thororen" },
        "guilds": [
            {
                "id": "100",
                "data_mode": "partial",
                "channel_updates": [{ "id": "110", "last_message_id": "999" }],
                "partial_updates": { "channels": [{ "id": "160", "type": 0 }], "deleted_channel_ids": ["120"] },
            },
            { "id": "200", "data_mode": "partial" },
            { "id": "300", "name": "Full", "data_mode": "full" },
        ],
    });
    let cached = |guild: GuildId| {
        (guild == GUILD).then(|| {
            json!({
                "properties": { "name": "Test Guild", "owner_id": "1" },
                "roles": [{ "id": "100", "position": 0, "permissions": "1024" }],
                "member_count": 3,
                "channels": [
                    { "id": "110", "type": 0, "guild_id": "100", "last_message_id": "900" },
                    { "id": "120", "type": 4, "guild_id": "100" },
                ],
                "members": [{ "user_id": "848339671629299742", "roles": [], "user": null }],
            })
        })
    };
    assert_eq!(fill_partial(&mut ready, cached), (1, 1));
    let mut state = State::default();
    state.apply("READY", ready, now());
    let guild = state.guild(GUILD).unwrap();
    assert_eq!(guild["name"], "Test Guild");
    assert_eq!(guild["member_count"], 3);
    assert!(guild.get("channel_updates").is_none());
    assert_eq!(state.channel(GENERAL).unwrap()["last_message_id"], "999");
    assert!(state.channel(CATEGORY).is_none());
    assert!(state.channel(ChannelId::new(160)).is_some());
    assert!(state.member(GUILD, THOROREN).is_some());
    assert_eq!(state.role(GUILD, RoleId::new(100)).unwrap()["permissions"], "1024");
    assert!(state.guild(GuildId::new(200)).unwrap().get("name").is_none());
    assert_eq!(state.guild(GuildId::new(300)).unwrap()["name"], "Full");
}
