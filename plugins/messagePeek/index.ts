import { timestampFromSnowflake } from "../shared/snowflake";

const { OptionType, definePlugin, definePluginSettings, stores, messages, RestAPI } = equicord;

const settings = definePluginSettings({
    hideMuted: {
        type: OptionType.BOOLEAN,
        description: "Hide message previews and timestamps for muted DMs and group chats.",
        default: false,
    },
});

const GIF_URL_RE = /https?:\/\/(\S+\.gif|tenor\.com|giphy\.com|klipy\.com)/i;
const IS_VOICE_MESSAGE = 1 << 13;

type AttachmentType = "image" | "gif" | "video" | "file";

const ATTACHMENT_LABELS: Record<AttachmentType, string> = {
    gif: "GIF",
    image: "image",
    video: "video",
    file: "file",
};

interface PeekEntry {
    messageId: string;
    author: string;
    content: string;
    at: number;
}

const latestByChannel = new Map<string, PeekEntry>();
const mutedDmChannels = new Set<string>();
let backfillToken = 0;
let backfillTimer: number | undefined;

function extractSnowflakeTimestamp(id: string | undefined): number {
    if (!id) return Date.now();
    try {
        return timestampFromSnowflake(id);
    } catch {
        return Date.now();
    }
}

function formatRelativeTime(timestamp: number): string {
    const diff = Math.max(0, Date.now() - timestamp);
    const minutes = Math.floor(diff / 60000);
    const hours = Math.floor(diff / 3600000);
    const days = Math.floor(diff / 86400000);

    if (days >= 365) return `${Math.floor(days / 365)}y`;
    if (days >= 30) return `${Math.floor(days / 30)}mo`;
    if (days > 0) return `${days}d`;
    if (hours > 0) return `${hours}h`;
    return `${Math.max(1, minutes)}m`;
}

function getAttachmentType(contentType = ""): AttachmentType {
    if (contentType === "image/gif") return "gif";
    if (contentType.startsWith("image/")) return "image";
    if (contentType.startsWith("video/")) return "video";
    return "file";
}

function pluralize(count: number, word: string): string {
    return `${count} ${count === 1 ? word : `${word}s`}`;
}

function formatMessagePreview(msg: Record<string, any>): string | null {
    if (typeof msg.content === "string" && msg.content.length > 0) {
        if (GIF_URL_RE.test(msg.content)) return "sent a GIF";
        return msg.content;
    }
    if ((Number(msg.flags) & IS_VOICE_MESSAGE) !== 0) {
        return "voice message";
    }
    if (Array.isArray(msg.attachments) && msg.attachments.length > 0) {
        const types: AttachmentType[] = msg.attachments.map((a: any) => getAttachmentType(String(a?.content_type ?? "")));
        const firstType = types[0];
        if (types.every(t => t === firstType)) {
            return pluralize(types.length, ATTACHMENT_LABELS[firstType]);
        }
        return pluralize(types.length, "file");
    }
    const stickers = msg.sticker_items ?? msg.stickerItems;
    if (Array.isArray(stickers) && stickers.length > 0 && stickers[0]?.name) {
        return String(stickers[0].name);
    }
    return null;
}

function formatAuthor(msg: Record<string, any>): string {
    const authorId = msg.author?.id ? String(msg.author.id) : "";
    const meId = stores.me()?.id ? String(stores.me()!.id) : "";
    if (authorId && meId && authorId === meId) return "You";
    const nick = authorId ? stores.relationship(authorId)?.nickname : undefined;
    return String(nick || msg.author?.global_name || msg.author?.globalName || msg.author?.username || "Unknown");
}

function recordMessage(channelId: string, msg: Record<string, any>): void {
    const preview = formatMessagePreview(msg);
    if (!preview) return;
    const messageId = String(msg.id ?? "");
    latestByChannel.set(channelId, {
        messageId,
        author: formatAuthor(msg),
        content: preview,
        at: extractSnowflakeTimestamp(messageId || undefined),
    });
}

function applyGuildSettingsEntry(entry: any): void {
    if (!entry || entry.guild_id != null) return;
    mutedDmChannels.clear();
    if (!Array.isArray(entry.channel_overrides)) return;
    for (const ov of entry.channel_overrides) {
        if (ov?.channel_id && ov.muted) {
            mutedDmChannels.add(String(ov.channel_id));
        }
    }
}

function isPrivateChannel(ch: Record<string, any> | undefined): boolean {
    if (!ch) return false;
    return !ch.guild_id && (ch.type === 1 || ch.type === 3 || ch.type === undefined);
}

async function hydratePrivateChannels(): Promise<void> {
    const token = ++backfillToken;
    const privateChannels = stores.channels()
        .filter(c => c?.id && !c.guild_id && (c.type === 1 || c.type === 3))
        .sort((a, b) => {
            const ta = extractSnowflakeTimestamp(String(a.last_message_id ?? a.id));
            const tb = extractSnowflakeTimestamp(String(b.last_message_id ?? b.id));
            return tb - ta;
        })
        .slice(0, 25);

    const toFetch: Record<string, any>[] = [];
    for (const ch of privateChannels) {
        const cid = String(ch.id);
        if (latestByChannel.has(cid)) continue;
        const cached = stores.messages(cid, 1)[0];
        if (cached) {
            recordMessage(cid, cached);
        } else {
            toFetch.push(ch);
        }
    }

    for (let i = 0; i < toFetch.length; i += 5) {
        if (token !== backfillToken) return;
        const batch = toFetch.slice(i, i + 5);
        await Promise.allSettled(
            batch.map(async ch => {
                const cid = String(ch.id);
                const res = await RestAPI.get<Record<string, any>[]>({
                    url: `/channels/${cid}/messages`,
                    query: { limit: 1 },
                });
                if (token !== backfillToken) return;
                const latest = Array.isArray(res?.body) ? res.body[0] : undefined;
                if (latest) recordMessage(cid, latest);
            }),
        );
        if (token !== backfillToken) return;
        if (i + 5 < toFetch.length) {
            await new Promise<void>(resolve => {
                backfillTimer = setTimeout(() => {
                    backfillTimer = undefined;
                    resolve();
                }, 3000);
            });
        }
    }
}

definePlugin({
    name: "MessagePeek",
    description: "Shows the last message preview and timestamp in the Direct Messages list.",
    tags: ["Appearance", "Chat"],
    authors: [
        { name: "prism", id: "390884143749136386" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    settings,

    start() {
        void hydratePrivateChannels();
    },

    stop() {
        backfillToken++;
        if (backfillTimer !== undefined) {
            clearTimeout(backfillTimer);
            backfillTimer = undefined;
        }
        latestByChannel.clear();
        mutedDmChannels.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            mutedDmChannels.clear();
            const ugs = Array.isArray(data?.user_guild_settings)
                ? data.user_guild_settings
                : Array.isArray(data?.user_guild_settings?.entries)
                    ? data.user_guild_settings.entries
                    : [];
            for (const entry of ugs) {
                applyGuildSettingsEntry(entry);
            }
            void hydratePrivateChannels();
        },
        USER_GUILD_SETTINGS_UPDATE(data: Record<string, any>) {
            applyGuildSettingsEntry(data);
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data?.channel_id || data.guild_id) return;
            const cid = String(data.channel_id);
            const ch = stores.channel(cid);
            if (ch && !isPrivateChannel(ch)) return;
            recordMessage(cid, data);
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.id || data.guild_id) return;
            const cid = String(data.channel_id);
            const existing = latestByChannel.get(cid);
            if (existing && existing.messageId === String(data.id)) {
                const merged = { ...stores.message(cid, String(data.id)), ...data };
                recordMessage(cid, merged);
            }
        },
        MESSAGE_DELETE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.id) return;
            const cid = String(data.channel_id);
            const deletedId = String(data.id);
            const existing = latestByChannel.get(cid);
            if (existing && existing.messageId === deletedId) {
                latestByChannel.delete(cid);
                const fallback = [...stores.messages(cid, 5)].reverse().find(m => m?.id && String(m.id) !== deletedId);
                if (fallback) recordMessage(cid, fallback);
            }
        },
    },

    commands: [
        {
            name: "dmpeeks",
            description: "Preview the latest messages seen across DM channels",
            usage: "/dmpeeks",
            execute(ctx) {
                const entries = [...latestByChannel.entries()]
                    .filter(([cid]) => {
                        const ch = stores.channel(cid);
                        if (ch?.guild_id) return false;
                        if (settings.store.hideMuted && mutedDmChannels.has(cid)) return false;
                        return true;
                    })
                    .sort((a, b) => b[1].at - a[1].at)
                    .slice(0, 10);

                const lines = entries.map(([cid, info]) => {
                    const ch = stores.channel(cid);
                    if (ch?.type === 1 && ch.recipients?.[0]?.system) {
                        return `• [${formatRelativeTime(info.at)}] Official Discord Message`;
                    }
                    return `• [${formatRelativeTime(info.at)}] ${info.author}: ${info.content.slice(0, 60)}`;
                });
                if (!lines.length) {
                    const fallbackDms = stores.channels()
                        .filter(c => c?.id && !c.guild_id && (c.type === 1 || c.type === 3))
                        .filter(c => !(settings.store.hideMuted && mutedDmChannels.has(String(c.id))))
                        .slice(0, 10);
                    for (const ch of fallbackDms) {
                        if (ch.type === 1 && ch.recipients?.[0]?.system) {
                            lines.push("• Official Discord Message");
                        } else if (ch.type === 3 && Array.isArray(ch.recipients)) {
                            lines.push(`• ${ch.name || "Group DM"}: ${ch.recipients.length + 1} Members`);
                        }
                    }
                }
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Recent DM previews:\n${lines.join("\n")}` : "No DM messages previewed yet.",
                );
                return { cancel: true };
            },
        },
    ],
});
