const { definePlugin, dataStore, messages, stores, styles, ui, native } = equicord;

const MAX_TIMESTAMPS = 2000;
const STORE_KEY = "reaction-timestamps";
const STYLE_ID = "reaction-timestamps";
const STYLE_CSS = `.vc-reaction-timestamps-name {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-left: 4px;
}
.vc-reaction-timestamps-time {
    color: var(--text-muted);
    font-size: 12px;
    line-height: 16px;
}`;

const timestamps = new Map<string, number>();
let running = false;
let removeStyle: (() => void) | undefined;
let removeMenu: (() => void) | undefined;

const formatter = typeof Intl !== "undefined" && typeof Intl.DateTimeFormat === "function"
    ? new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "medium" })
    : null;

function formatTs(ts: number): string {
    try {
        return formatter ? formatter.format(ts) : new Date(ts).toISOString();
    } catch {
        return new Date(ts).toISOString();
    }
}

function emojiKey(emoji: any): string {
    return `${emoji?.name ?? ""}:${emoji?.id ?? ""}`;
}

function makeKey(channelId: string, messageId: string, userId: string, emoji: any): string {
    return `${channelId}:${messageId}:${userId}:${emojiKey(emoji)}`;
}

function persist(): void {
    void dataStore.set(STORE_KEY, Object.fromEntries(timestamps));
}

function remember(channelId: string, messageId: string, userId: string, emoji: any): void {
    const key = makeKey(channelId, messageId, userId, emoji);
    timestamps.set(key, Date.now());
    while (timestamps.size > MAX_TIMESTAMPS) {
        const oldest = timestamps.keys().next().value;
        if (!oldest) break;
        timestamps.delete(oldest);
    }
    persist();
}

function formatMessageReactionTimes(channelId: string, messageId: string): string[] {
    const prefix = `${channelId}:${messageId}:`;
    const entries: Array<{ ts: number; line: string }> = [];
    for (const [key, ts] of timestamps.entries()) {
        if (!key.startsWith(prefix)) continue;
        const rest = key.slice(prefix.length);
        const [userId, emojiName, emojiId] = rest.split(":");
        const user = stores.user(userId);
        const who = user?.global_name || user?.username || userId;
        const emojiDisplay = emojiId ? `:${emojiName || "emoji"}:` : (emojiName || "?");
        entries.push({ ts, line: `${emojiDisplay} by ${who} at ${formatTs(ts)}` });
    }
    entries.sort((a, b) => a.ts - b.ts);
    return entries.map(e => e.line);
}

definePlugin({
    name: "ReactionTimestamps",
    description: "Shows each reaction time in the reaction popout.",
    authors: [{ name: "Kurt", id: "112222963276750848" }],
    tags: ["Reactions", "Chat"],

    async start() {
        running = true;
        removeStyle = styles.register(STYLE_ID, STYLE_CSS);
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-reaction-timestamps",
            label: "Reaction Timestamps",
            icon: "icons/Clock.svg",
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("ReactionTimestamps: missing message context.", "warning");
                    return;
                }
                const lines = formatMessageReactionTimes(event.channelId, event.messageId);
                ui.modals.alert(
                    "Reaction Timestamps",
                    lines.length ? lines.join("\n") : `No reaction timestamps recorded for message ${event.messageId}.`,
                );
            },
        });
        const saved = await dataStore.get<Record<string, number>>(STORE_KEY);
        if (!running) return;
        if (saved && typeof saved === "object") {
            for (const [k, v] of Object.entries(saved)) {
                if (typeof v === "number" && !timestamps.has(k)) {
                    timestamps.set(k, v);
                }
            }
            while (timestamps.size > MAX_TIMESTAMPS) {
                const oldest = timestamps.keys().next().value;
                if (!oldest) break;
                timestamps.delete(oldest);
            }
        }
    },

    stop() {
        running = false;
        removeStyle?.();
        removeStyle = undefined;
        removeMenu?.();
        removeMenu = undefined;
        timestamps.clear();
    },

    gateway: {
        MESSAGE_REACTION_ADD(data: Record<string, any>) {
            if (data?.optimistic) return;
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            remember(String(data.channel_id), String(data.message_id), String(data.user_id), data.emoji);
        },
        MESSAGE_REACTION_ADD_MANY(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !Array.isArray(data?.reactions)) return;
            const channelId = String(data.channel_id);
            const messageId = String(data.message_id);
            for (const reaction of data.reactions) {
                if (!reaction?.emoji || !Array.isArray(reaction?.users)) continue;
                for (const userId of reaction.users) {
                    remember(channelId, messageId, String(userId), reaction.emoji);
                }
            }
        },
        MESSAGE_REACTION_REMOVE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            if (timestamps.delete(makeKey(String(data.channel_id), String(data.message_id), String(data.user_id), data.emoji))) {
                persist();
            }
        },
        MESSAGE_REACTION_REMOVE_EMOJI(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.emoji) return;
            const prefix = `${data.channel_id}:${data.message_id}:`;
            const suffix = `:${emojiKey(data.emoji)}`;
            let changed = false;
            for (const key of Array.from(timestamps.keys())) {
                if (key.startsWith(prefix) && key.endsWith(suffix)) {
                    timestamps.delete(key);
                    changed = true;
                }
            }
            if (changed) persist();
        },
        MESSAGE_REACTION_REMOVE_ALL(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id) return;
            const prefix = `${data.channel_id}:${data.message_id}:`;
            let changed = false;
            for (const key of Array.from(timestamps.keys())) {
                if (key.startsWith(prefix)) {
                    timestamps.delete(key);
                    changed = true;
                }
            }
            if (changed) persist();
        },
        MESSAGE_DELETE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.id) return;
            const prefix = `${data.channel_id}:${data.id}:`;
            let changed = false;
            for (const key of Array.from(timestamps.keys())) {
                if (key.startsWith(prefix)) {
                    timestamps.delete(key);
                    changed = true;
                }
            }
            if (changed) persist();
        },
    },

    commands: [
        {
            name: "reactiontimes",
            description: "Show recorded reaction timestamps for a message",
            usage: "/reactiontimes <messageId>",
            execute(ctx) {
                const msgId = ctx.args[0];
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /reactiontimes <messageId>");
                    return { cancel: true };
                }
                const lines = formatMessageReactionTimes(ctx.channelId, msgId);
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? lines.join("\n") : `No reaction timestamps recorded for message ${msgId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
