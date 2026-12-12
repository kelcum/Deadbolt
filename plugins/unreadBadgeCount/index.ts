const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const settings = definePluginSettings({
    showOnMutedChannels: {
        description: "Show unread count on muted channels",
        type: OptionType.BOOLEAN,
        default: false,
    },
    notificationCountLimit: {
        description: "Show +99 instead of true amount",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

const unreadCounts = new Map<string, number>();
const mutedGuilds = new Set<string>();
const mutedChannels = new Set<string>();
const mutedThreads = new Set<string>();

function applyGuildSettingsEntry(entry: Record<string, any>): void {
    if (!entry || typeof entry !== "object") return;
    const guildId = entry.guild_id ? String(entry.guild_id) : null;
    if (guildId) {
        if (entry.muted) mutedGuilds.add(guildId);
        else mutedGuilds.delete(guildId);
    }
    if (Array.isArray(entry.channel_overrides)) {
        for (const ov of entry.channel_overrides) {
            const cid = ov?.channel_id ? String(ov.channel_id) : "";
            if (!cid) continue;
            if (ov.muted) mutedChannels.add(cid);
            else mutedChannels.delete(cid);
        }
    }
}

function isChannelMuted(channelId: string): boolean {
    if (mutedChannels.has(channelId) || mutedThreads.has(channelId)) return true;
    const ch = stores.channel(channelId);
    const guildId = ch?.guild_id ? String(ch.guild_id) : "";
    return guildId ? mutedGuilds.has(guildId) : false;
}

definePlugin({
    name: "UnreadCountBadge",
    description: "Shows unread message count badges on channels in the channel list",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [{ name: "Joona", id: "297410829589020673" }],
    settings,

    stop() {
        unreadCounts.clear();
        mutedGuilds.clear();
        mutedChannels.clear();
        mutedThreads.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            unreadCounts.clear();
            mutedGuilds.clear();
            mutedChannels.clear();
            mutedThreads.clear();
            const entries = Array.isArray(data?.user_guild_settings?.entries)
                ? data.user_guild_settings.entries
                : Array.isArray(data?.user_guild_settings)
                    ? data.user_guild_settings
                    : [];
            for (const entry of entries) applyGuildSettingsEntry(entry);

            const readEntries = Array.isArray(data?.read_state?.entries)
                ? data.read_state.entries
                : Array.isArray(data?.read_state)
                    ? data.read_state
                    : [];
            for (const rs of readEntries) {
                const cid = rs?.id ? String(rs.id) : "";
                const count = Number(rs?.mention_count) || 0;
                if (cid && count > 0) unreadCounts.set(cid, count);
            }
        },
        USER_GUILD_SETTINGS_UPDATE(data: Record<string, any>) {
            applyGuildSettingsEntry(data);
        },
        THREAD_MEMBER_UPDATE(data: Record<string, any>) {
            const cid = data?.id ? String(data.id) : "";
            if (!cid) return;
            if (data?.muted) mutedThreads.add(cid);
            else if (data?.muted === false) mutedThreads.delete(cid);
        },
        THREAD_DELETE(data: Record<string, any>) {
            const cid = data?.id ? String(data.id) : "";
            if (!cid) return;
            unreadCounts.delete(cid);
            mutedThreads.delete(cid);
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const me = stores.me();
            if (!cid) return;
            if (me?.id && data?.author?.id === me.id) {
                unreadCounts.delete(cid);
                return;
            }
            unreadCounts.set(cid, (unreadCounts.get(cid) ?? 0) + 1);
        },
        MESSAGE_ACK(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            if (cid) unreadCounts.delete(cid);
        },
        CHANNEL_DELETE(data: Record<string, any>) {
            const cid = data?.id ? String(data.id) : "";
            if (cid) {
                unreadCounts.delete(cid);
                mutedChannels.delete(cid);
                mutedThreads.delete(cid);
            }
        },
        GUILD_DELETE(data: Record<string, any>) {
            const gid = data?.id ? String(data.id) : "";
            if (gid) mutedGuilds.delete(gid);
        },
    },

    commands: [
        {
            name: "unreads",
            description: "List channels with unread message counts tracked in this session",
            usage: "/unreads",
            execute(ctx) {
                const visible: [string, number][] = [];
                for (const [cid, count] of unreadCounts.entries()) {
                    if (count <= 0) continue;
                    if (!settings.store.showOnMutedChannels && isChannelMuted(cid)) continue;
                    visible.push([cid, count]);
                }
                if (visible.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "No unread messages tracked.");
                    return { cancel: true };
                }
                const lines: string[] = [];
                for (const [cid, count] of visible) {
                    const ch = stores.channel(cid);
                    const badge = settings.store.notificationCountLimit && count > 99 ? "+99" : String(count);
                    lines.push(`• #${ch?.name || cid}: ${badge}`);
                }
                messages.sendBotMessage(ctx.channelId, `Unread channels:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
