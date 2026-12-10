import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, stores, messages, RestAPI, ui, native } = equicord;

const settings = definePluginSettings({
    clickableAvatars: {
        description: "While this is enabled, clicking a reacting user's avatar will open their profile instead of adding the reaction",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

const MAX_CACHE = 500;
const reactionUsers = new Map<string, Set<string>>();
let running = false;
let unregMenu: (() => void) | null = null;
let unregPopover: (() => void) | null = null;
const activeTimers = new Set<number>();

function sleepCancellable(ms: number): Promise<void> {
    return new Promise(resolve => {
        const id = setTimeout(() => {
            activeTimers.delete(id);
            resolve();
        }, ms);
        activeTimers.add(id);
    });
}

function emojiKey(emoji: any): string {
    if (!emoji) return "";
    return emoji.id ? `${emoji.name}:${emoji.id}` : String(emoji.name ?? "");
}

function cacheKey(channelId: string, messageId: string, emoji: string): string {
    return `${channelId}:${messageId}:${emoji}`;
}

function recordReaction(channelId: string, messageId: string, emoji: string, userId: string): void {
    if (!emoji) return;
    const key = cacheKey(channelId, messageId, emoji);
    let set = reactionUsers.get(key);
    if (!set) {
        if (reactionUsers.size >= MAX_CACHE) {
            const oldest = reactionUsers.keys().next().value;
            if (oldest) reactionUsers.delete(oldest);
        }
        set = new Set();
        reactionUsers.set(key, set);
    }
    set.add(userId);
}

function removeReaction(channelId: string, messageId: string, emoji: string, userId: string): void {
    const key = cacheKey(channelId, messageId, emoji);
    const set = reactionUsers.get(key);
    if (!set) return;
    set.delete(userId);
    if (set.size === 0) reactionUsers.delete(key);
}

function clearMessageReactions(channelId: string, messageId: string, emoji?: string): void {
    if (emoji !== undefined) {
        reactionUsers.delete(cacheKey(channelId, messageId, emoji));
        return;
    }
    const prefix = `${channelId}:${messageId}:`;
    for (const key of Array.from(reactionUsers.keys())) {
        if (key.startsWith(prefix)) reactionUsers.delete(key);
    }
}

function formatUserName(userId: string): string {
    const u = stores.user(userId);
    if (u?.global_name) return `${u.global_name} (${u.username})`;
    if (u?.username) return String(u.username);
    return `<@${userId}>`;
}

function getTrackedReactionLines(channelId: string, messageId: string, filterEmoji?: string): string[] {
    const prefix = `${channelId}:${messageId}:`;
    const lines: string[] = [];
    for (const [key, users] of reactionUsers.entries()) {
        if (!key.startsWith(prefix)) continue;
        const em = key.slice(prefix.length);
        if (filterEmoji && em !== filterEmoji) continue;
        const names = Array.from(users).map(formatUserName).join(", ");
        lines.push(`${em}: ${names}`);
    }
    return lines;
}

async function fetchEmojiReactors(channelId: string, messageId: string, emoji: string, type = 0): Promise<string[]> {
    const res = await RestAPI.get<any[]>({
        url: `/channels/${channelId}/messages/${messageId}/reactions/${encodeURIComponent(emoji)}`,
        query: { limit: 100, type },
    });
    if (!running) return [];
    const list = Array.isArray(res.body) ? res.body : [];
    const names: string[] = [];
    for (const u of list) {
        if (u?.id) recordReaction(channelId, messageId, emoji, String(u.id));
        const label = u?.global_name || u?.username || u?.id;
        if (label) names.push(String(label));
    }
    return names;
}

async function openWhoReactedModal(event: Equicord.UiClickEvent): Promise<void> {
    const msg = await getContextMessage(event);
    if (!running) return;
    const channelId = event.channelId ?? msg?.channel_id;
    const messageId = event.messageId ?? msg?.id;
    if (!channelId || !messageId) {
        native.showToast?.("WhoReacted: could not resolve message.", "info");
        return;
    }
    let lines = getTrackedReactionLines(channelId, messageId);
    const reactions = Array.isArray(msg?.reactions) ? msg.reactions : [];
    const needsFetch = reactions.length > 0 && (
        lines.length === 0 ||
        reactions.some((r: any) => {
            const key = emojiKey(r?.emoji);
            if (!key) return false;
            const tracked = reactionUsers.get(cacheKey(channelId, messageId, key))?.size ?? 0;
            const total = Number(r?.count ?? 0);
            return total > tracked;
        })
    );
    if (needsFetch) {
        const fetched: string[] = [];
        const slice = reactions.slice(0, 10);
        for (let i = 0; i < slice.length; i++) {
            if (!running) return;
            const r = slice[i];
            const key = emojiKey(r?.emoji);
            if (!key) continue;
            const seen = new Set<string>();
            const names: string[] = [];
            try {
                const normalCount = Number(r?.count_details?.normal ?? r?.count ?? 1);
                const burstCount = Number(r?.count_details?.burst ?? 0);
                if (normalCount > 0) {
                    for (const n of await fetchEmojiReactors(channelId, messageId, key, 0)) {
                        if (!seen.has(n)) {
                            seen.add(n);
                            names.push(n);
                        }
                    }
                }
                if (running && burstCount > 0) {
                    await sleepCancellable(250);
                    if (!running) return;
                    for (const n of await fetchEmojiReactors(channelId, messageId, key, 1)) {
                        if (!seen.has(n)) {
                            seen.add(n);
                            names.push(n);
                        }
                    }
                }
                if (names.length > 0) fetched.push(`${key}: ${names.join(", ")}`);
            } catch {
                // ignore individual reaction fetch failures
            }
            if (i + 1 < slice.length && running) {
                await sleepCancellable(250);
            }
        }
        if (!running) return;
        if (fetched.length > 0) lines = fetched;
    }
    if (lines.length === 0) {
        ui.modals.alert("Who Reacted", "No reactions found for this message.");
        return;
    }
    const text = lines.join("\n");
    ui.modals.confirm({
        title: "Who Reacted",
        body: text,
        confirmText: "Copy List",
        onConfirm() {
            if (native.copyToClipboard?.(text)) {
                native.showToast?.("Copied reactor list to clipboard.", "success");
            }
        },
    });
}

definePlugin({
    name: "WhoReacted",
    description: "Renders the avatars of users who reacted to a message",
    tags: ["Reactions", "Chat", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Kanna", id: "317728561106518019" },
        { name: "newwares", id: "421405303951851520" },
        { name: "paige", id: "1375697625864601650" },
    ],
    settings,

    start() {
        running = true;
        unregPopover = ui.messagePopover.add("who-reacted", {
            icon: "icons/ViewReaction.svg",
            tooltip: "View Reactors",
            color: "default",
            onClick(event) {
                void openWhoReactedModal(event);
            },
        });

        unregMenu = ui.contextMenus.add("message", {
            id: "vc-who-reacted",
            label: "Who Reacted",
            icon: "icons/ViewReaction.svg",
            onClick(event) {
                void openWhoReactedModal(event);
            },
        });
    },

    stop() {
        running = false;
        for (const id of activeTimers) clearTimeout(id);
        activeTimers.clear();
        unregPopover?.();
        unregPopover = null;
        unregMenu?.();
        unregMenu = null;
        reactionUsers.clear();
    },

    gateway: {
        READY() {
            reactionUsers.clear();
        },
        MESSAGE_REACTION_ADD(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            recordReaction(String(data.channel_id), String(data.message_id), emojiKey(data.emoji), String(data.user_id));
        },
        MESSAGE_REACTION_ADD_MANY(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !Array.isArray(data?.reactions)) return;
            const channelId = String(data.channel_id);
            const messageId = String(data.message_id);
            for (const r of data.reactions) {
                const key = emojiKey(r?.emoji);
                if (!key || !Array.isArray(r?.users)) continue;
                for (const uid of r.users) {
                    if (uid) recordReaction(channelId, messageId, key, String(uid));
                }
            }
        },
        MESSAGE_REACTION_REMOVE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            removeReaction(String(data.channel_id), String(data.message_id), emojiKey(data.emoji), String(data.user_id));
        },
        MESSAGE_REACTION_REMOVE_EMOJI(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.emoji) return;
            clearMessageReactions(String(data.channel_id), String(data.message_id), emojiKey(data.emoji));
        },
        MESSAGE_REACTION_REMOVE_ALL(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id) return;
            clearMessageReactions(String(data.channel_id), String(data.message_id));
        },
        MESSAGE_DELETE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.id) return;
            clearMessageReactions(String(data.channel_id), String(data.id));
        },
        MESSAGE_DELETE_BULK(data: Record<string, any>) {
            if (!data?.channel_id || !Array.isArray(data?.ids)) return;
            for (const id of data.ids) {
                if (id) clearMessageReactions(String(data.channel_id), String(id));
            }
        },
    },

    commands: [
        {
            name: "whoreacted",
            description: "List users who reacted to a message in this channel",
            usage: "/whoreacted <messageId> [emoji]",
            execute(ctx) {
                const [msgId, filterEmoji] = ctx.args;
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /whoreacted <messageId> [emoji]");
                    return { cancel: true };
                }
                const lines = getTrackedReactionLines(ctx.channelId, msgId, filterEmoji);
                if (lines.length > 0) {
                    messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                } else if (filterEmoji) {
                    void fetchEmojiReactors(ctx.channelId, msgId, filterEmoji)
                        .then(names => {
                            messages.sendBotMessage(
                                ctx.channelId,
                                names.length ? `${filterEmoji}: ${names.join(", ")}` : `No reactors found for ${filterEmoji}.`,
                            );
                        })
                        .catch(() => {
                            messages.sendBotMessage(ctx.channelId, `No tracked reactions found for message ${msgId}.`);
                        });
                } else {
                    const cachedMsg = stores.message(ctx.channelId, msgId);
                    if (Array.isArray(cachedMsg?.reactions) && cachedMsg.reactions.length > 0) {
                        void Promise.all(
                            cachedMsg.reactions.slice(0, 10).map(async (r: any) => {
                                const key = emojiKey(r?.emoji);
                                if (!key) return null;
                                try {
                                    const names = await fetchEmojiReactors(ctx.channelId, msgId, key);
                                    return names.length ? `${key}: ${names.join(", ")}` : null;
                                } catch {
                                    return null;
                                }
                            }),
                        ).then(results => {
                            const out = results.filter((x): x is string => Boolean(x));
                            messages.sendBotMessage(
                                ctx.channelId,
                                out.length ? out.join("\n") : `No tracked reactions found for message ${msgId}.`,
                            );
                        });
                    } else {
                        messages.sendBotMessage(ctx.channelId, `No tracked reactions found for message ${msgId}.`);
                    }
                }
                return { cancel: true };
            },
        },
    ],
});
