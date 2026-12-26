import { addChannelToolbarButton, updateHeaderBarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showOnMutedChannels: {
        onChange: refresh,
        description: "Show unread count on muted channels",
        type: OptionType.BOOLEAN,
        default: false,
    },
    notificationCountLimit: {
        onChange: refresh,
        description: "Show +99 instead of true amount",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

const unread = new Map<string, { guild: string; ids: Set<string>; }>();
let current: string | undefined;
let activeGuild: string | undefined;
let remove: (() => void) | undefined;

function refresh() {
    const selected = current ?? SelectedChannelStore.getChannelId();
    const guild = selected && ChannelStore.getChannel(selected)?.guild_id;
    activeGuild = guild || undefined;
    const children: Equicord.UiNode[] = [];
    if (guild && unread.size) {
        const { showOnMutedChannels, notificationCountLimit } = settings.store;
        const overrides = showOnMutedChannels ? [] : GuildStore.getGuildSettings().find(g => g.guild_id === guild)?.channel_overrides ?? [];
        for (const [id, entry] of unread) {
            if (entry.guild !== guild) continue;
            const channel = ChannelStore.getChannel(id);
            if (!channel?.name || channel.guild_id !== guild || channel.thread_metadata?.archived) continue;
            if (!showOnMutedChannels && (channel.member?.muted || overrides.some((o: any) => o.muted && (o.channel_id === id || o.channel_id === channel.parent_id)))) continue;
            const count = entry.ids.size;
            const text = notificationCountLimit && count > 99 ? "+99" : count === 1000 ? "1000+" : String(count);
            children.push({ type: "text", text: "#" + channel.name, size: 12 }, { type: "badge", text, bg: "#5865f2", color: "#ffffff" });
            if (children.length === 6) break;
        }
    }
    if (!children.length) {
        remove?.();
        remove = undefined;
        return;
    }
    const node: Equicord.UiNode = { type: "row", children, gap: 4 };
    if (remove) updateHeaderBarButton("unread-count", { node });
    else remove = addChannelToolbarButton("unread-count", { node });
}

function clear() {
    unread.clear();
    current = undefined;
    activeGuild = undefined;
    remove?.();
    remove = undefined;
}

function discard({ id }: { id: string; }) {
    if (unread.delete(id)) refresh();
}

function readThrough(channelId: string, messageId: string) {
    const entry = unread.get(channelId);
    if (!entry || !messageId) return;
    for (const id of entry.ids) {
        if (id.length < messageId.length || (id.length === messageId.length && id <= messageId)) entry.ids.delete(id);
    }
    if (!entry.ids.size) unread.delete(channelId);
    refresh();
}

function deleted({ channel_id, id, ids }: Record<string, any>) {
    const entry = unread.get(channel_id);
    if (!entry) return;
    for (const messageId of ids ?? [id]) entry.ids.delete(messageId);
    if (!entry.ids.size) unread.delete(channel_id);
    refresh();
}

definePlugin({
    name: "UnreadCountBadge",
    description: "Shows unread counts for new channel and thread messages in the toolbar.",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [Devs.Joona],
    settings,
    stop: clear,
    gateway: {
        READY: clear,
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            current = channelId;
            refresh();
        },
        MESSAGE_CREATE({ id, channel_id, guild_id, author }: Record<string, any>) {
            if (!guild_id || !channel_id || !author?.id || typeof id !== "string") return;
            if (author.id === UserStore.getCurrentUser()?.id) return readThrough(channel_id, id);
            const entry = unread.get(channel_id) ?? { guild: guild_id, ids: new Set<string>() };
            if (entry.ids.has(id)) return;
            if (entry.ids.size >= 1000) entry.ids.delete(entry.ids.values().next().value!);
            entry.ids.add(id);
            unread.delete(channel_id);
            if (unread.size >= 256) unread.delete(unread.keys().next().value!);
            unread.set(channel_id, entry);
            if (!activeGuild || activeGuild === guild_id) refresh();
        },
        MESSAGE_ACK({ channel_id, message_id, ack_type, read_state_type }: Record<string, any>) {
            if (!(ack_type ?? read_state_type)) readThrough(channel_id, message_id);
        },
        MESSAGE_DELETE: deleted,
        MESSAGE_DELETE_BULK: deleted,
        CHANNEL_DELETE: discard,
        THREAD_DELETE: discard,
        USER_GUILD_SETTINGS_UPDATE: refresh,
        THREAD_UPDATE: refresh,
    },
});
