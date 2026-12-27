import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore } from "@api/Stores";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const ID = "unread-channels-only";
const THREADS = [10, 11, 12];

const settings = definePluginSettings({}).withPrivateSettings<{
    guilds?: string[];
}>();

let hidden = new Set<string>();
let active = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let interval: ReturnType<typeof setInterval> | undefined;

const enabled = () => settings.store.guilds ?? [];

function refresh() {
    if (!active) return;
    const keep = new Set(equicord.stores.unreadChannels().map(({ channel_id }) => channel_id));
    const selected = equicord.stores.activeChannelId();
    if (selected) keep.add(selected);
    for (const id of keep) {
        const parent = ChannelStore.getChannel(id)?.parent_id;
        if (parent) keep.add(parent);
    }
    hidden = new Set(enabled().flatMap(guild => ChannelStore.getChannels(guild))
        .filter(({ id, type }) => !THREADS.includes(type) && !keep.has(id))
        .map(({ id }) => id));
    if (!hidden.size) return unregisterStyle(ID);
    const keys = [...hidden].map(id => `[data-native-key="${id}"]`).join(", ");
    registerStyle(ID, `:is(#ch, #ch-wrap, #ch-outer, #ch-dnd):is(${keys}) { display: none !important; }`);
}

function schedule() {
    timer ??= setTimeout(() => {
        timer = undefined;
        refresh();
    }, 500);
}

const scheduleGuild = ({ guild_id }: Record<string, any>) => {
    if (enabled().includes(guild_id)) schedule();
};

function toggle(guildId: string) {
    const guilds = enabled();
    settings.store.guilds = guilds.includes(guildId) ? guilds.filter(id => id !== guildId) : [...guilds, guildId];
    refresh();
}

const guildMenu: NavContextMenuPatchCallback = (children, { guildId }) => {
    if (!guildId) return;
    children.push({
        id: "vc-unread-channels-only",
        label: "Show Unread Channels Only",
        checked: enabled().includes(guildId),
        onClick: () => toggle(guildId),
    });
};

definePlugin({
    name: "UnreadChannelsOnly",
    description: "Adds Show Unread Channels Only to a server's menu, which hides every channel without new messages in that server until you turn it off.",
    tags: ["Servers", "Organisation"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "guild-header-popout": guildMenu,
        "guild-context": guildMenu,
    },

    gateway: {
        READY: schedule,
        MESSAGE_CREATE({ channel_id }: Record<string, any>) {
            const parent = ChannelStore.getChannel(channel_id)?.parent_id;
            if (hidden.has(channel_id) || parent && hidden.has(parent)) schedule();
        },
        MESSAGE_ACK: schedule,
        PASSIVE_UPDATE_V1: scheduleGuild,
        PASSIVE_UPDATE_V2: scheduleGuild,
        CHANNEL_CREATE: scheduleGuild,
        CHANNEL_UPDATE: scheduleGuild,
        CHANNEL_DELETE: scheduleGuild,
        GUILD_CREATE: schedule,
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
        hidden.clear();
        unregisterStyle(ID);
    },
});
