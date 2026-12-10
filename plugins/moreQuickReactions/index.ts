const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native, storage } = equicord;

const RECENT_REACTIONS_KEY = "MoreQuickReactions_recent";
let running = false;

function syncMenuMeta(): void {
    if (!removeMenu) return;
    ui.contextMenus.update("message", "vc-more-quick-reactions", {
        reactionCount: reactionLimit(),
        rows: settings.store.rows,
        columns: settings.store.columns,
        compactMode: settings.store.compactMode,
        scroll: settings.store.scroll,
    });
}

const settings = definePluginSettings({
    reactionCount: {
        description: "Number of reactions (0-42)",
        type: OptionType.NUMBER,
        restartNeeded: true,
        default: 5,
        onChange(value) {
            const clamped = Math.max(0, Math.min(42, Math.floor(Number(value) || 0)));
            if (clamped !== value) settings.store.reactionCount = clamped;
            syncMenuMeta();
        },
    },
    frequentEmojis: {
        description: "Use frequently used emojis instead of favorite emojis",
        type: OptionType.BOOLEAN,
        restartNeeded: true,
        default: true,
    },
    rows: {
        description: "Rows of quick reactions to display",
        type: OptionType.SLIDER,
        default: 2,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        onChange: syncMenuMeta,
    },
    columns: {
        description: "Columns of quick reactions to display",
        type: OptionType.SLIDER,
        default: 4,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        onChange: syncMenuMeta,
    },
    compactMode: {
        description: "Scales the buttons to 75% of their original scale, whilst increasing the inner emoji to 125% scale. Emojis will be 93.75% of the original size. Recommended to have a minimum of 5 columns",
        type: OptionType.BOOLEAN,
        default: false,
        onChange: syncMenuMeta,
    },
    scroll: {
        description: "Enable scrolling the list of emojis",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: syncMenuMeta,
    },
});

const DEFAULT_EMOJIS = ["👍", "❤️", "😂", "🔥", "😮", "😢", "🎉", "👀"];
const SNOWFLAKE_RE = /^\d{17,20}$/;

function reactionLimit(): number {
    const count = Number(settings.store.reactionCount);
    return Number.isFinite(count) ? Math.max(0, Math.min(42, Math.floor(count))) : 5;
}

function encodeReactionEmoji(emoji: string): string {
    const cleaned = emoji.replace(/^<a?:([^:>]+):(\d+)>$/, "$1:$2");
    const customMatch = /^([^:]+):(\d+)$/.exec(cleaned);
    if (customMatch) {
        return `${encodeURIComponent(customMatch[1])}:${customMatch[2]}`;
    }
    return encodeURIComponent(cleaned);
}

function pickQuickEmojis(channelId: string): string[] {
    const count = reactionLimit();
    if (count === 0) return [];
    const counts = new Map<string, number>();
    if (settings.store.frequentEmojis) {
        for (const m of stores.messages(channelId, 50)) {
            if (!Array.isArray(m?.reactions)) continue;
            for (const r of m.reactions) {
                const em = r?.emoji;
                if (!em?.name) continue;
                const key = em.id ? `${em.name}:${em.id}` : String(em.name);
                counts.set(key, (counts.get(key) ?? 0) + (Number(r.count) || 1));
            }
        }
    }
    const frequent = [...counts.entries()]
        .sort((a, b) => b[1] - a[1])
        .map(([k]) => k);
    const savedRaw = storage.get<string[]>(RECENT_REACTIONS_KEY, []);
    const personal = Array.isArray(savedRaw) ? savedRaw : [];
    const merged = settings.store.frequentEmojis
        ? [...new Set([...frequent, ...personal, ...DEFAULT_EMOJIS])]
        : [...new Set([...personal, ...DEFAULT_EMOJIS])];
    return merged.slice(0, count);
}

let removeMenu: (() => void) | null = null;
const pendingTimers = new Set<number>();

function clearTimers(): void {
    for (const id of pendingTimers) clearTimeout(id);
    pendingTimers.clear();
}

definePlugin({
    name: "MoreQuickReactions",
    description: "Improves the quick react buttons in the message context menu.",
    tags: ["Emotes", "Reactions", "Customisation", "Shortcuts"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Sqaaakoi", id: "259558259491340288" },
        { name: "i am me", id: "984392761929256980" },
    ],
    settings,

    start() {
        running = true;
        removeMenu = ui.contextMenus.add("message", {
            icon: "icons/ReactionPlus.svg",
            id: "vc-more-quick-reactions",
            label: "Quick Reactions",
            reactionCount: reactionLimit(),
            rows: settings.store.rows,
            columns: settings.store.columns,
            compactMode: settings.store.compactMode,
            scroll: settings.store.scroll,
            onClick(event) {
                const channelId = event.channelId;
                const messageId = event.messageId;
                if (!channelId || !messageId) {
                    native.showToast?.("MoreQuickReactions: no target message selected.", "warning");
                    return;
                }
                const candidates = pickQuickEmojis(channelId);
                if (!candidates.length) {
                    native.showToast?.("MoreQuickReactions: reaction count is set to 0.", "warning");
                    return;
                }
                const msg = stores.message(channelId, String(messageId));
                const alreadyMine = new Set<string>();
                if (Array.isArray(msg?.reactions)) {
                    for (const r of msg.reactions) {
                        if (r?.me && r?.emoji?.name) {
                            alreadyMine.add(r.emoji.id ? `${r.emoji.name}:${r.emoji.id}` : String(r.emoji.name));
                        }
                    }
                }
                const chosen = candidates.find(e => !alreadyMine.has(e));
                if (!chosen) {
                    native.showToast?.("Already reacted with all configured quick reactions.", "info");
                    return;
                }
                void RestAPI.put(`/channels/${channelId}/messages/${messageId}/reactions/${encodeReactionEmoji(chosen)}/@me`)
                    .then(() => {
                        if (running) native.showToast?.(`Reacted with ${chosen}`, "success");
                    })
                    .catch(() => {
                        if (running) native.showToast?.(`Failed to add reaction ${chosen}.`, "danger");
                    });
            },
        });
    },

    stop() {
        running = false;
        clearTimers();
        removeMenu?.();
        removeMenu = null;
    },

    gateway: {
        MESSAGE_REACTION_ADD(data: { user_id?: string; emoji?: { id?: string | null; name?: string } }) {
            const meId = stores.me()?.id;
            if (!meId || String(data?.user_id ?? "") !== String(meId) || !data?.emoji?.name) return;
            const key = data.emoji.id ? `${data.emoji.name}:${data.emoji.id}` : String(data.emoji.name);
            const saved = storage.get<string[]>(RECENT_REACTIONS_KEY, []);
            const next = [key, ...(Array.isArray(saved) ? saved.filter(k => k !== key) : [])].slice(0, 42);
            storage.set(RECENT_REACTIONS_KEY, next);
        },
    },

    commands: [
        {
            name: "qreact",
            description: "Quickly add one or more reactions to a message",
            usage: "/qreact [messageId] <emoji...>",
            execute(ctx) {
                const hasExplicitId = SNOWFLAKE_RE.test(ctx.args[0] ?? "");
                const msgId = hasExplicitId
                    ? ctx.args[0]
                    : stores.messages(ctx.channelId, 1)[0]?.id;
                const emojis = hasExplicitId ? ctx.args.slice(1) : ctx.args;
                if (!msgId || emojis.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /qreact [messageId] <emoji1> [emoji2...]");
                    return { cancel: true };
                }
                const limit = Math.max(1, reactionLimit());
                const batch = emojis.slice(0, limit);
                batch.forEach((em, idx) => {
                    const encoded = encodeReactionEmoji(em);
                    const send = () => {
                        void RestAPI.put(`/channels/${ctx.channelId}/messages/${msgId}/reactions/${encoded}/@me`)
                            .catch(() => native.showToast?.(`Failed to add reaction ${em}.`, "danger"));
                    };
                    if (idx === 0) {
                        send();
                    } else {
                        const timerId = setTimeout(() => {
                            pendingTimers.delete(timerId);
                            send();
                        }, idx * 260);
                        pendingTimers.add(timerId);
                    }
                });
                return { cancel: true };
            },
        },
    ],
});
