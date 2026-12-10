const { OptionType, definePlugin, definePluginSettings, stores, messages, ui, native } = equicord;

const IndicatorMode = {
    Dots: 1,
    Avatars: 2,
} as const;

const HEADER_ID = "typing-indicator";
const TYPING_TTL_MS = 10_000;

interface TypingEntry {
    expiresAt: number;
    nick?: string;
}

const typingMap = new Map<string, Map<string, TypingEntry>>();
const mutedChannels = new Set<string>();
const mutedGuilds = new Set<string>();
let removeHeaderBtn: (() => void) | null = null;
let pruneTimer: number | undefined;

const settings = definePluginSettings({
    includeCurrentChannel: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for the currently selected channel",
        default: true,
    },
    includeMutedChannels: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for muted channels.",
        default: false,
        onChange: updateHeaderButton,
    },
    includeIgnoredUsers: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for ignored users.",
        default: false,
        onChange: updateHeaderButton,
    },
    includeBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for blocked users.",
        default: false,
        onChange: updateHeaderButton,
    },
    indicatorMode: {
        type: OptionType.SELECT,
        description: "How should the indicator be displayed?",
        options: [
            { label: "Avatars and animated dots", value: IndicatorMode.Dots | IndicatorMode.Avatars, default: true },
            { label: "Animated dots", value: IndicatorMode.Dots },
            { label: "Avatars", value: IndicatorMode.Avatars },
        ],
    },
});

function recordGuildMuteSettings(entry: Record<string, any>): void {
    if (!entry) return;
    if (entry.guild_id != null) {
        const gid = String(entry.guild_id);
        if (entry.muted) mutedGuilds.add(gid);
        else mutedGuilds.delete(gid);
    }
    if (Array.isArray(entry.channel_overrides)) {
        for (const ov of entry.channel_overrides) {
            if (typeof ov?.channel_id !== "string") continue;
            if (ov.muted) mutedChannels.add(ov.channel_id);
            else mutedChannels.delete(ov.channel_id);
        }
    }
}

function isChannelMuted(channelId: string): boolean {
    if (mutedChannels.has(channelId)) return true;
    const ch = stores.channel(channelId);
    if (ch?.parent_id && mutedChannels.has(String(ch.parent_id))) return true;
    if (ch?.guild_id && mutedGuilds.has(String(ch.guild_id))) return true;
    return false;
}

function shouldIncludeUser(userId: string): boolean {
    if (userId === stores.me()?.id) return false;
    const rel = stores.relationship(userId);
    if (!settings.store.includeBlockedUsers && rel?.type === 2) return false;
    if (!settings.store.includeIgnoredUsers && rel?.user_ignored) return false;
    return true;
}

function getDisplayName(userId: string, nick?: string): string {
    if (nick) return nick;
    const user = stores.user(userId);
    return user?.global_name || user?.username || userId;
}

function pruneExpired(now = Date.now()): void {
    for (const [cid, users] of typingMap.entries()) {
        for (const [uid, entry] of users.entries()) {
            if (entry.expiresAt <= now) users.delete(uid);
        }
        if (users.size === 0) typingMap.delete(cid);
    }
}

function getActiveByChannel(): Array<{ channelId: string; names: string[]; }> {
    pruneExpired();
    const result: Array<{ channelId: string; names: string[]; }> = [];
    for (const [cid, users] of typingMap.entries()) {
        if (!settings.store.includeMutedChannels && isChannelMuted(cid)) continue;
        const names: string[] = [];
        for (const [uid, entry] of users.entries()) {
            if (shouldIncludeUser(uid)) names.push(getDisplayName(uid, entry.nick));
        }
        if (names.length) result.push({ channelId: cid, names });
    }
    return result;
}

function formatTypers(names: string[]): string {
    if (names.length === 1) return `${names[0]} is typing`;
    if (names.length === 2) return `${names[0]} and ${names[1]} are typing`;
    if (names.length === 3) return `${names[0]}, ${names[1]}, and ${names[2]} are typing`;
    return `${names[0]}, ${names[1]}, and ${names.length - 2} others are typing`;
}

function formatSummary(entries: Array<{ channelId: string; names: string[]; }>): string {
    if (!entries.length) return "Nobody is currently typing";
    return entries
        .map(({ channelId, names }) => {
            const ch = stores.channel(channelId);
            const chLabel = ch?.name ? `#${ch.name}` : `<#${channelId}>`;
            return `${chLabel}: ${formatTypers(names)}`;
        })
        .join(" | ");
}

function updateHeaderButton(): void {
    const active = getActiveByChannel();
    const anyTyping = active.length > 0;
    ui.headerBar.update(HEADER_ID, {
        icon: "icons/ChatDots.svg",
        tooltip: anyTyping ? `Typing: ${formatSummary(active)}` : "Typing Indicator (nobody typing)",
        active: anyTyping,
        color: anyTyping ? "brand" : "default",
    });
}

definePlugin({
    name: "TypingIndicator",
    description: "Adds an indicator if someone is typing on a channel.",
    tags: ["Notifications", "Appearance", "Servers"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "fawn", id: "336678828233588736" },
        { name: "Sqaaakoi", id: "259558259491340288" },
    ],
    settings,

    start() {
        removeHeaderBtn = ui.headerBar.add(HEADER_ID, {
            label: "Typing",
            icon: "icons/ChatDots.svg",
            tooltip: "Typing Indicator (nobody typing)",
            active: false,
            color: "default",
            onClick() {
                const active = getActiveByChannel();
                native.showToast?.(formatSummary(active), "info");
            },
        });
        pruneTimer = setInterval(() => {
            if (typingMap.size > 0) {
                pruneExpired();
                updateHeaderButton();
            }
        }, 3000);
    },

    stop() {
        clearInterval(pruneTimer);
        pruneTimer = undefined;
        removeHeaderBtn?.();
        removeHeaderBtn = null;
        typingMap.clear();
        mutedChannels.clear();
        mutedGuilds.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            mutedChannels.clear();
            mutedGuilds.clear();
            const ugs = data?.user_guild_settings?.entries ?? data?.user_guild_settings;
            if (Array.isArray(ugs)) {
                for (const entry of ugs) recordGuildMuteSettings(entry);
            }
        },
        USER_GUILD_SETTINGS_UPDATE(entry: Record<string, any>) {
            recordGuildMuteSettings(entry);
            updateHeaderButton();
        },
        TYPING_START(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const uid = data?.user_id ? String(data.user_id) : "";
            if (!cid || !uid || uid === stores.me()?.id) return;
            const nick = typeof data?.member?.nick === "string" && data.member.nick
                ? data.member.nick
                : (typeof data?.member?.user?.global_name === "string" && data.member.user.global_name
                    ? data.member.user.global_name
                    : undefined);
            let users = typingMap.get(cid);
            if (!users) {
                users = new Map();
                typingMap.set(cid, users);
            }
            users.set(uid, { expiresAt: Date.now() + TYPING_TTL_MS, nick });
            updateHeaderButton();
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const uid = data?.author?.id ? String(data.author.id) : "";
            if (typingMap.get(cid)?.delete(uid)) {
                if (typingMap.get(cid)?.size === 0) typingMap.delete(cid);
                updateHeaderButton();
            }
        },
    },

    commands: [
        {
            name: "whostyping",
            description: "List users currently typing in this channel (or all tracked channels)",
            usage: "/whostyping [channelId|all]",
            execute(ctx) {
                pruneExpired();
                if (ctx.args[0]?.toLowerCase() === "all") {
                    const active = getActiveByChannel();
                    messages.sendBotMessage(
                        ctx.channelId,
                        active.length ? `Currently typing:\n${active.map(e => `- <#${e.channelId}>: ${e.names.join(", ")}`).join("\n")}` : "Nobody is currently typing in any tracked channel.",
                    );
                    return { cancel: true };
                }
                const cid = ctx.args[0] || ctx.channelId;
                const users = typingMap.get(cid);
                const active: string[] = [];
                if (users) {
                    for (const [uid, entry] of users.entries()) {
                        if (shouldIncludeUser(uid)) active.push(getDisplayName(uid, entry.nick));
                    }
                }
                messages.sendBotMessage(
                    ctx.channelId,
                    active.length ? `Currently typing in <#${cid}>: ${active.join(", ")}` : `Nobody is currently typing in <#${cid}>.`,
                );
                return { cancel: true };
            },
        },
    ],
});
