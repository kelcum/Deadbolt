const { OptionType, RestAPI, definePlugin, definePluginSettings, log, native, storage, users } = equicord;

const settings = definePluginSettings({
    offlineRemovals: {
        type: OptionType.BOOLEAN,
        description: "Notify you when starting discord if you were removed while offline.",
        default: true,
    },
    friends: {
        type: OptionType.BOOLEAN,
        description: "Notify when a friend removes you",
        default: true,
    },
    friendRequestCancels: {
        type: OptionType.BOOLEAN,
        description: "Notify when a friend request is cancelled",
        default: true,
    },
    servers: {
        type: OptionType.BOOLEAN,
        description: "Notify when removed from a server",
        default: true,
    },
    groups: {
        type: OptionType.BOOLEAN,
        description: "Notify when removed from a group chat",
        default: true,
    },
});

type Lists = {
    guilds: Record<string, string>;
    groups: Record<string, string>;
    friends: Record<string, string>;
    requests: Record<string, string>;
};

interface Relationship {
    id: string;
    type: number;
    user?: { username: string; };
}

interface Group {
    id: string;
    type: number;
    name?: string | null;
    recipients?: { username: string; }[];
}

let me: string | undefined;
let lists: Lists = { guilds: {}, groups: {}, friends: {}, requests: {} };
let checking = false;

function notify(text: string) {
    native.showToast?.(text);
}

function save() {
    if (me) storage.set(me, lists);
}

function groupName(group: Group) {
    return group.name || (group.recipients ?? []).map(r => r.username).join(", ");
}

function track({ id, type, user }: Relationship) {
    const name = user?.username ?? lists.friends[id] ?? lists.requests[id] ?? users.get(id)?.username ?? id;
    delete lists.friends[id];
    delete lists.requests[id];
    if (type === 1) lists.friends[id] = name;
    if (type === 3) lists.requests[id] = name;
}

function leftGroup(id: string) {
    const name = lists.groups[id];
    if (name == null) return;
    delete lists.groups[id];
    save();
    if (settings.store.groups) notify(`You were removed from the group ${name}.`);
}

async function syncAndRunChecks() {
    if (checking) return;
    checking = true;
    try {
        const [user, guilds, channels, relationships] = await Promise.all(
            ["/users/@me", "/users/@me/guilds", "/users/@me/channels", "/users/@me/relationships"].map(url => RestAPI.get(url)),
        );
        me = user.body.id as string;
        const old = storage.get<Lists | undefined>(me);
        lists = {
            guilds: Object.fromEntries(guilds.body.map((guild: { id: string; name: string; }) => [guild.id, guild.name])),
            groups: Object.fromEntries(channels.body.filter((channel: Group) => channel.type === 3).map((group: Group) => [group.id, groupName(group)])),
            friends: {},
            requests: {},
        };
        relationships.body.forEach(track);
        save();
        if (!old || !settings.store.offlineRemovals) return;

        if (settings.store.groups) {
            for (const [id, name] of Object.entries(old.groups)) {
                if (!(id in lists.groups)) notify(`You are no longer in the group ${name}.`);
            }
        }
        if (settings.store.servers) {
            for (const [id, name] of Object.entries(old.guilds)) {
                if (!(id in lists.guilds)) notify(`You are no longer in the server ${name}.`);
            }
        }
        if (settings.store.friends) {
            for (const [id, name] of Object.entries(old.friends)) {
                if (!(id in lists.friends)) notify(`You are no longer friends with ${name}.`);
            }
        }
        if (settings.store.friendRequestCancels) {
            const kept = new Set(relationships.body.filter((r: Relationship) => [1, 2, 3, 4].includes(r.type)).map((r: Relationship) => r.id));
            for (const [id, name] of Object.entries(old.requests)) {
                if (!kept.has(id)) notify(`Friend request from ${name} has been revoked.`);
            }
        }
    } catch (e) {
        log.warn(`could not load your servers, groups and friends: ${e instanceof Error ? e.message : e}`);
    } finally {
        checking = false;
    }
}

definePlugin({
    name: "RelationshipNotifier",
    description: "Notifies you when a friend, group chat, or server removes you.",
    authors: [{ name: "nick", id: "347884694408265729" }],
    tags: ["Friends", "Notifications"],
    settings,
    start() {
        if (!native.showToast) log.warn("not supported on this Discord build");
        setTimeout(syncAndRunChecks, 5000);
    },
    gateway: {
        READY: syncAndRunChecks,
        GUILD_CREATE(guild: { id: string; name?: string; properties?: { name: string; }; unavailable?: boolean; }) {
            const name = guild.properties?.name ?? guild.name;
            if (guild.unavailable || !name) return;
            lists.guilds[guild.id] = name;
            save();
        },
        GUILD_DELETE({ id, unavailable }: { id: string; unavailable?: boolean; }) {
            const name = lists.guilds[id];
            if (unavailable || name == null) return;
            delete lists.guilds[id];
            save();
            if (settings.store.servers) notify(`You were removed from the server ${name}.`);
        },
        CHANNEL_CREATE(channel: Group) {
            if (channel.type !== 3) return;
            lists.groups[channel.id] = groupName(channel);
            save();
        },
        CHANNEL_DELETE({ id, type }: Group) {
            if (type === 3) leftGroup(id);
        },
        CHANNEL_RECIPIENT_REMOVE({ channel_id, user }: { channel_id: string; user: { id: string; }; }) {
            if (user.id === me) leftGroup(channel_id);
        },
        RELATIONSHIP_ADD(relationship: Relationship) {
            track(relationship);
            save();
        },
        RELATIONSHIP_UPDATE(relationship: Relationship) {
            track(relationship);
            save();
        },
        RELATIONSHIP_REMOVE({ id, type }: Relationship) {
            const name = lists.friends[id] ?? lists.requests[id] ?? users.get(id)?.username;
            delete lists.friends[id];
            delete lists.requests[id];
            save();
            if (name == null) return;
            if (type === 1 && settings.store.friends) notify(`${name} removed you as a friend.`);
            if (type === 3 && settings.store.friendRequestCancels) notify(`A friend request from ${name} has been removed.`);
        },
    },
});
