const { OptionType, definePlugin, definePluginSettings, stores, messages, RestAPI, native } = equicord;

const MentionOptions = {
    DISABLED: 0,
    ENABLED: 1,
    NO_REPLY_MENTION_PLUGIN: 2,
} as const;

const REPLYABLE_TYPES = new Set([0, 19, 20, 21, 23]);
const EPHEMERAL_FLAG = 1 << 6;

const settings = definePluginSettings({
    shouldMention: {
        type: OptionType.SELECT,
        description: "Ping reply by default",
        options: [
            { label: "Follow NoReplyMention plugin (if enabled)", value: MentionOptions.NO_REPLY_MENTION_PLUGIN, default: true },
            { label: "Enabled", value: MentionOptions.ENABLED },
            { label: "Disabled", value: MentionOptions.DISABLED },
        ],
    },
    ignoreBlockedAndIgnored: {
        type: OptionType.BOOLEAN,
        description: "Ignore messages by blocked/ignored users when navigating",
        default: true,
    },
});

function isBlockedOrIgnored(userId: string): boolean {
    if (!userId) return false;
    const rel = stores.relationship(userId);
    if (rel && (rel.type === 2 || rel.user_ignored === true)) return true;
    return stores.blocked().some(r => String(r?.id) === userId);
}

function isEligibleMessage(m: Record<string, any> | undefined, ownOnly: boolean): boolean {
    if (!m?.id) return false;
    if (m.deleted) return false;
    if (typeof m.type === "number" && !REPLYABLE_TYPES.has(m.type)) return false;
    if (typeof m.flags === "number" && (m.flags & EPHEMERAL_FLAG) !== 0) return false;
    const authorId = String(m?.author?.id ?? "");
    if (ownOnly) {
        const meId = String(stores.me()?.id ?? "");
        if (!meId || authorId !== meId) return false;
    }
    if (settings.store.ignoreBlockedAndIgnored && isBlockedOrIgnored(authorId)) return false;
    return true;
}

function resolveShouldMention(): boolean {
    const mode = Number(settings.store.shouldMention);
    if (mode === MentionOptions.DISABLED) return false;
    if (mode === MentionOptions.ENABLED) return true;
    const enabled = native.getDebugInfo?.()?.enabledPlugins;
    if (Array.isArray(enabled) && enabled.includes("NoReplyMention")) return false;
    return true;
}

definePlugin({
    name: "QuickReply",
    description: "Reply to (ctrl + up/down) and edit (ctrl + shift + up/down) messages via keybinds",
    tags: ["Chat", "Shortcuts"],
    authors: [
        { name: "fawn", id: "336678828233588736" },
        { name: "V", id: "343383572805058560" },
        { name: "pylix", id: "492949202121261067" },
    ],
    settings,

    commands: [
        {
            name: "qreply",
            description: "Quickly reply to the latest eligible message (or a specific message ID) in this channel",
            usage: "/qreply [messageId] <text>",
            execute(ctx) {
                let targetId = "";
                let bodyText = "";
                if (ctx.args.length >= 2 && /^\d{17,20}$/.test(ctx.args[0])) {
                    targetId = ctx.args[0];
                    bodyText = ctx.args.slice(1).join(" ").trim();
                } else {
                    bodyText = ctx.rawArgs.trim();
                    const list = stores.messages(ctx.channelId, 50);
                    for (let i = list.length - 1; i >= 0; i--) {
                        const m = list[i];
                        if (!isEligibleMessage(m, false)) continue;
                        targetId = String(m.id);
                        break;
                    }
                }
                if (!targetId || !bodyText) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /qreply [messageId] <reply text>");
                    return { cancel: true };
                }
                const repliedUser = resolveShouldMention();
                void RestAPI.post({
                    url: `/channels/${ctx.channelId}/messages`,
                    body: {
                        content: bodyText,
                        message_reference: { message_id: targetId, channel_id: ctx.channelId },
                        allowed_mentions: { replied_user: repliedUser },
                    },
                }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "QuickReply: failed to send reply.");
                });
                return { cancel: true };
            },
        },
        {
            name: "qedit",
            description: "Quickly edit your latest message (or a specific message ID) in this channel",
            usage: "/qedit [messageId] <new text>",
            execute(ctx) {
                let targetId = "";
                let bodyText = "";
                if (ctx.args.length >= 2 && /^\d{17,20}$/.test(ctx.args[0])) {
                    targetId = ctx.args[0];
                    bodyText = ctx.args.slice(1).join(" ").trim();
                } else {
                    bodyText = ctx.rawArgs.trim();
                    const list = stores.messages(ctx.channelId, 50);
                    for (let i = list.length - 1; i >= 0; i--) {
                        const m = list[i];
                        if (!isEligibleMessage(m, true)) continue;
                        targetId = String(m.id);
                        break;
                    }
                }
                if (!targetId || !bodyText) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /qedit [messageId] <new text>");
                    return { cancel: true };
                }
                void RestAPI.patch({
                    url: `/channels/${ctx.channelId}/messages/${targetId}`,
                    body: { content: bodyText },
                }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "QuickReply: failed to edit message.");
                });
                return { cancel: true };
            },
        },
    ],
});
