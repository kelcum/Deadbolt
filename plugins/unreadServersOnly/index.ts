import { addServerListElement } from "@api/ServerList";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore, UserStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    onlyUnread: {
        type: OptionType.BOOLEAN,
        description: "Only show servers with unread messages or mentions. You can also toggle this by right clicking any server.",
        default: false,
        onChange: () => refresh(),
    },
});

const hidden = new Map<string, () => void>();
const mentioned = new Set<string>();
let active = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let interval: ReturnType<typeof setInterval> | undefined;

const isMuted = (entry?: Record<string, any>) => Boolean(entry?.muted)
    && !(entry?.mute_config?.end_time && Date.parse(entry.mute_config.end_time) < Date.now());

function unreadGuilds(): Set<string> {
    const settingsByGuild = new Map(equicord.stores.guildSettings().map(entry => [entry.guild_id, entry]));
    const unread = equicord.stores.unreadChannels();
    const unreadIds = new Set(unread.map(ack => ack.channel_id));
    for (const id of mentioned) if (!unreadIds.has(id)) mentioned.delete(id);

    const guilds = new Set<string>();
    for (const { channel_id } of unread) {
        const channel = ChannelStore.getChannel(channel_id);
        if (!channel?.guild_id || !PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)) continue;
        const guild = settingsByGuild.get(channel.guild_id);
        const parent = channel.parent_id ? ChannelStore.getChannel(channel.parent_id) : undefined;
        const ids = [channel_id, channel.parent_id, parent?.parent_id];
        const muted = isMuted(guild) || guild?.channel_overrides?.some((entry: Record<string, any>) => ids.includes(entry.channel_id) && isMuted(entry));
        if (!muted || mentioned.has(channel_id)) guilds.add(channel.guild_id);
    }
    const selected = ChannelStore.getChannel(equicord.stores.activeChannelId() ?? "")?.guild_id;
    if (selected) guilds.add(selected);
    return guilds;
}

function refresh() {
    if (!active) return;
    const keep = settings.store.onlyUnread ? unreadGuilds() : undefined;
    const hide = new Set(keep ? GuildStore.getGuilds().map(({ id }) => id).filter(id => !keep.has(id)) : []);
    for (const [id, remove] of hidden) {
        if (hide.has(id)) continue;
        remove();
        hidden.delete(id);
    }
    for (const id of hide) {
        if (!hidden.has(id)) hidden.set(id, addServerListElement(`unread-servers-only-${id}`, { position: "guild", hideGuild: true }, id));
    }
}

function schedule() {
    timer ??= setTimeout(() => {
        timer = undefined;
        refresh();
    }, 1000);
}

definePlugin({
    name: "UnreadServersOnly",
    description: "Adds a toggle to the server right click menu that hides every server without unread messages from the server list.",
    tags: ["Servers", "Organisation"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "guild-context": children => {
            children.push({
                id: "vc-unreadserversonly",
                label: "Only Show Unread Servers",
                checked: settings.store.onlyUnread,
                onClick() {
                    settings.store.onlyUnread = !settings.store.onlyUnread;
                    refresh();
                },
            });
        },
    },

    gateway: {
        READY() {
            mentioned.clear();
            schedule();
        },
        MESSAGE_CREATE(message: Record<string, any>) {
            const me = UserStore.getCurrentUser()?.id;
            if (message.mentions?.some((user: { id: string; }) => user.id === me)) mentioned.add(message.channel_id);
            if (hidden.has(message.guild_id)) schedule();
        },
        MESSAGE_ACK: schedule,
        GUILD_CREATE: schedule,
        GUILD_DELETE: schedule,
        USER_GUILD_SETTINGS_UPDATE: schedule,
        "equicord:channel-select": schedule,
    },

    start() {
        active = true;
        refresh();
        interval = setInterval(refresh, 60_000);
    },

    stop() {
        active = false;
        clearTimeout(timer);
        clearInterval(interval);
        timer = undefined;
        mentioned.clear();
        for (const remove of hidden.values()) remove();
        hidden.clear();
    },
});
