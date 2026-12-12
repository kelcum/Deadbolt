const { OptionType, definePlugin, definePluginSettings, stores, messages, native, ui } = equicord;

const HEADER_ID = "auto-jump-to-message";

const settings = definePluginSettings({
    onlyWhenUnfocused: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Only automatically jump to messages when Discord's window is unfocused.",
    },
});

let lastIncoming: { guildId: string | null; channelId: string; messageId: string; } | null = null;
const mutedGuilds = new Set<string>();
const mutedChannels = new Set<string>();
let removeHeaderBtn: (() => void) | null = null;

function isEntryMuted(entry: Record<string, any>): boolean {
    if (!entry?.muted) return false;
    const endTime = entry?.mute_config?.end_time;
    if (typeof endTime === "string" && endTime) {
        const parsed = Date.parse(endTime);
        if (Number.isFinite(parsed) && parsed <= Date.now()) return false;
    }
    return true;
}

function ingestGuildSettings(entry: Record<string, any>): void {
    if (!entry || typeof entry !== "object") return;
    const gid = entry.guild_id ? String(entry.guild_id) : null;
    if (gid) {
        if (isEntryMuted(entry)) mutedGuilds.add(gid);
        else mutedGuilds.delete(gid);
    }
    if (Array.isArray(entry.channel_overrides)) {
        for (const ov of entry.channel_overrides) {
            if (!ov?.channel_id) continue;
            const cid = String(ov.channel_id);
            if (isEntryMuted(ov)) mutedChannels.add(cid);
            else mutedChannels.delete(cid);
        }
    }
}

function isChannelMuted(channelId: string, guildId?: string | null): boolean {
    if (mutedChannels.has(channelId)) return true;
    const ch = stores.channel(channelId);
    if (ch?.parent_id && mutedChannels.has(String(ch.parent_id))) return true;
    const gid = guildId ?? (ch?.guild_id ? String(ch.guild_id) : null);
    if (gid && mutedGuilds.has(gid)) return true;
    return false;
}

function syncHeaderButton(): void {
    if (!lastIncoming) {
        ui.headerBar.update(HEADER_ID, {
            tooltip: "No unread incoming message yet",
            active: false,
            color: "muted",
        });
        return;
    }
    const chName = stores.channel(lastIncoming.channelId)?.name;
    ui.headerBar.update(HEADER_ID, {
        tooltip: chName ? `Jump to latest message in #${chName}` : "Jump to latest incoming message",
        active: true,
        color: "brand",
    });
}

definePlugin({
    name: "AutoJumpToMessage",
    description: "Automatically opens the channel from new messages.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "k304", id: "255004979637649408" }],
    settings,

    start() {
        removeHeaderBtn = ui.headerBar.add(HEADER_ID, {
            icon: "icons/ChatArrowRight.svg",
            tooltip: "No unread incoming message yet",
            label: "Jump to Latest",
            active: false,
            color: "muted",
            onClick() {
                if (!lastIncoming) {
                    native.showToast?.("No new incoming message tracked yet.", "info");
                    return;
                }
                const target = lastIncoming;
                const deepLink = `discord://-/channels/${target.guildId || "@me"}/${target.channelId}/${target.messageId}`;
                const webUrl = `https://discord.com/channels/${target.guildId || "@me"}/${target.channelId}/${target.messageId}`;
                if (native.openExternal) {
                    native.openExternal(deepLink);
                } else {
                    native.copyToClipboard?.(webUrl);
                    native.showToast?.(`Copied jump link: ${webUrl}`, "info");
                }
                ui.headerBar.update(HEADER_ID, { active: false, color: "default" });
            },
        });
    },

    stop() {
        removeHeaderBtn?.();
        removeHeaderBtn = null;
        lastIncoming = null;
        mutedGuilds.clear();
        mutedChannels.clear();
    },

    gateway: {
        READY(data: { user_guild_settings?: { entries?: Record<string, any>[]; } | Record<string, any>[]; }) {
            const entries = Array.isArray(data?.user_guild_settings)
                ? data.user_guild_settings
                : Array.isArray(data?.user_guild_settings?.entries)
                    ? data.user_guild_settings.entries
                    : [];
            for (const entry of entries) ingestGuildSettings(entry);
        },
        USER_GUILD_SETTINGS_UPDATE(entry: Record<string, any>) {
            ingestGuildSettings(entry);
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const me = stores.me();
            if (!data?.id || !data?.channel_id) return;
            if (me?.id && String(data.author?.id ?? "") === String(me.id)) return;
            const channelId = String(data.channel_id);
            const guildId = data.guild_id ? String(data.guild_id) : null;
            if (isChannelMuted(channelId, guildId)) return;

            lastIncoming = {
                guildId,
                channelId,
                messageId: String(data.id),
            };
            syncHeaderButton();
        },
    },

    commands: [
        {
            name: "jumpunread",
            description: "Copy the jump link to the latest incoming message received",
            usage: "/jumpunread",
            execute(ctx) {
                if (!lastIncoming) {
                    messages.sendBotMessage(ctx.channelId, "No new incoming message tracked yet.");
                    return { cancel: true };
                }
                const url = `https://discord.com/channels/${lastIncoming.guildId || "@me"}/${lastIncoming.channelId}/${lastIncoming.messageId}`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Latest incoming message: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
