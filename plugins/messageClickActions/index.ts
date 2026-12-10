import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, storage, ui, stores, RestAPI, native } = equicord;

const MAX_ADDITIONAL_REACT_EMOJIS = 8;
const ADDITIONAL_REACTION_DELAY_MS = 300;

const ACTIONS = [
    { label: "None", value: "NONE" },
    { label: "Delete", value: "DELETE" },
    { label: "Copy Link", value: "COPY_LINK" },
    { label: "Copy ID", value: "COPY_ID" },
    { label: "Copy Content", value: "COPY_CONTENT" },
    { label: "Copy User ID", value: "COPY_USER_ID" },
    { label: "Edit", value: "EDIT" },
    { label: "Reply", value: "REPLY" },
    { label: "React", value: "REACT" },
    { label: "Open Thread", value: "OPEN_THREAD" },
    { label: "Open Tab", value: "OPEN_TAB" },
] as const;

const DOUBLE_CLICK_OWN_ACTIONS = [
    { label: "None", value: "NONE" },
    { label: "Delete", value: "DELETE" },
    { label: "Reply", value: "REPLY" },
    { label: "Edit", value: "EDIT" },
    { label: "Quote", value: "QUOTE" },
    { label: "Copy Content", value: "COPY_CONTENT" },
    { label: "Copy Link", value: "COPY_LINK" },
    { label: "Copy ID", value: "COPY_ID" },
    { label: "Copy User ID", value: "COPY_USER_ID" },
    { label: "React", value: "REACT" },
    { label: "Pin", value: "PIN" },
] as const;

const DOUBLE_CLICK_OTHERS_ACTIONS = [
    { label: "None", value: "NONE" },
    { label: "Delete", value: "DELETE" },
    { label: "Reply", value: "REPLY" },
    { label: "Quote", value: "QUOTE" },
    { label: "Copy Content", value: "COPY_CONTENT" },
    { label: "Copy Link", value: "COPY_LINK" },
    { label: "Copy ID", value: "COPY_ID" },
    { label: "Copy User ID", value: "COPY_USER_ID" },
    { label: "React", value: "REACT" },
    { label: "Pin", value: "PIN" },
] as const;

const MODIFIERS = [
    { label: "None", value: "NONE" },
    { label: "Shift", value: "SHIFT" },
    { label: "Ctrl", value: "CTRL" },
    { label: "Alt", value: "ALT" },
] as const;

const SINGLE_CLICK_MODIFIERS = [
    { label: "Backspace", value: "BACKSPACE" },
    { label: "Delete", value: "DELETE" },
    ...MODIFIERS,
] as const;

const settings = definePluginSettings({
    singleClickAction: {
        type: OptionType.SELECT,
        description: "Action on single click (your messages)",
        options: ACTIONS,
        default: "DELETE",
    },
    singleClickModifier: {
        type: OptionType.SELECT,
        description: "Modifier required for single click action (your messages)",
        options: SINGLE_CLICK_MODIFIERS,
        default: "BACKSPACE",
    },
    singleClickOthersAction: {
        type: OptionType.SELECT,
        description: "Action on single click (others' messages)",
        options: ACTIONS,
        default: "DELETE",
    },
    singleClickOthersModifier: {
        type: OptionType.SELECT,
        description: "Modifier required for single click action (others' messages)",
        options: SINGLE_CLICK_MODIFIERS,
        default: "BACKSPACE",
    },
    doubleClickAction: {
        type: OptionType.SELECT,
        description: "Action on double-click (your messages)",
        options: DOUBLE_CLICK_OWN_ACTIONS,
        default: "EDIT",
    },
    doubleClickOthersAction: {
        type: OptionType.SELECT,
        description: "Action on double-click (others' messages)",
        options: DOUBLE_CLICK_OTHERS_ACTIONS,
        default: "REPLY",
    },
    doubleClickModifier: {
        type: OptionType.SELECT,
        description: "Modifier required for double-click action",
        options: MODIFIERS,
        default: "NONE",
    },
    tripleClickAction: {
        type: OptionType.SELECT,
        description: "Action on triple-click",
        options: ACTIONS,
        default: "REACT",
    },
    tripleClickModifier: {
        type: OptionType.SELECT,
        description: "Modifier required for triple-click action",
        options: MODIFIERS,
        default: "NONE",
    },
    reactEmoji: {
        type: OptionType.COMPONENT,
        description: "Emoji to use for react actions.",
        render(): Equicord.UiNode {
            return {
                type: "input",
                id: "mca-emoji",
                value: storage.get<string>("reactEmoji", "💀"),
                placeholder: "💀 or name:id",
                action: "set-emoji",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-emoji" && typeof value === "string") {
                storage.set("reactEmoji", value.trim() || "💀");
            }
        },
    },
    addAdditionalReacts: {
        type: OptionType.BOOLEAN,
        description: "Also add additional configured reaction emojis",
        default: false,
    },
    additionalReactEmojis: {
        type: OptionType.COMPONENT,
        description: `Additional emojis to add when using React action (comma/newline separated, max ${MAX_ADDITIONAL_REACT_EMOJIS})`,
        render(): Equicord.UiNode | null {
            if (!settings.store.addAdditionalReacts) return null;
            return {
                type: "input",
                id: "mca-extra",
                value: storage.get<string>("additionalReactEmojis", ""),
                placeholder: `comma/newline separated, max ${MAX_ADDITIONAL_REACT_EMOJIS}`,
                action: "set-extra",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-extra" && typeof value === "string") {
                storage.set("additionalReactEmojis", value);
            }
        },
    },
    disableInDms: {
        type: OptionType.BOOLEAN,
        description: "Disable all click actions in direct messages",
        default: false,
    },
    disableInSystemDms: {
        type: OptionType.BOOLEAN,
        description: "Disable all click actions in system DMs",
        default: true,
    },
    clickTimeout: {
        type: OptionType.NUMBER,
        description: "Timeout to distinguish double/triple clicks (ms)",
        default: 300,
    },
    doubleClickHoldThreshold: {
        type: OptionType.NUMBER,
        description: "Max hold time for double-click actions (ms). Holding longer allows text selection",
        default: 150,
    },
    deferDoubleClickForTriple: {
        type: OptionType.BOOLEAN,
        description: "Delay double-click to allow triple-click actions (disables triple-click when off)",
        default: false,
    },
    selectionHoldTimeout: {
        type: OptionType.NUMBER,
        description: "Timeout to allow text selection (ms)",
        default: 300,
    },
    quoteWithReply: {
        type: OptionType.BOOLEAN,
        description: "When quoting, also reply to the message",
        default: true,
    },
    useSelectionForQuote: {
        type: OptionType.BOOLEAN,
        description: "When quoting, use selected text if available",
        default: false,
    },
});

function normalizeEmoji(emoji: string): string | null {
    const trimmed = emoji.trim();
    if (!trimmed) return null;
    const customMatch = trimmed.match(/^(?:<(?:(a):)?|:)?([\w-]+?)(?:~\d+)?:([0-9]+)>?$/);
    if (customMatch) return `${customMatch[2]}:${customMatch[3]}`;
    return trimmed;
}

function getConfiguredReactionEmojis(): string[] {
    const base = normalizeEmoji(storage.get<string>("reactEmoji", "💀"));
    const list: (string | null)[] = [base];
    if (settings.store.addAdditionalReacts) {
        const extra = storage.get<string>("additionalReactEmojis", "")
            .split(/[\n,]/g)
            .map(normalizeEmoji)
            .filter((e): e is string => Boolean(e))
            .slice(0, MAX_ADDITIONAL_REACT_EMOJIS);
        list.push(...extra);
    }
    return Array.from(new Set(list.filter((e): e is string => Boolean(e))));
}

async function reactWithConfiguredEmojis(channelId: string, msg: Record<string, any>): Promise<void> {
    const [primary, ...additional] = getConfiguredReactionEmojis();
    if (!primary) return;

    const reactions: Record<string, any>[] = Array.isArray(msg.reactions) ? msg.reactions : [];
    const hasReacted = reactions.some(r => {
        const reactionEmoji = r?.emoji?.id ? `${r.emoji.name}:${r.emoji.id}` : r?.emoji?.name;
        return Boolean(r?.me) && reactionEmoji === primary;
    });

    const primaryUrl = `/channels/${channelId}/messages/${msg.id}/reactions/${encodeURIComponent(primary)}/@me`;
    try {
        if (hasReacted) await RestAPI.del({ url: primaryUrl });
        else await RestAPI.put({ url: primaryUrl });
    } catch {
        native.showToast?.("Cannot react: missing permissions or invalid emoji.", "critical");
        return;
    }

    for (const emoji of additional) {
        await new Promise<void>(resolve => setTimeout(resolve, ADDITIONAL_REACTION_DELAY_MS));
        try {
            await RestAPI.put({
                url: `/channels/${channelId}/messages/${msg.id}/reactions/${encodeURIComponent(emoji)}/@me`,
            });
        } catch {
            // Continue remaining reactions even if one fails
        }
    }
}

async function runConfiguredAction(action: string, channelId: string, msg: Record<string, any>): Promise<void> {
    const channel = stores.channel(channelId);
    const guildId = channel?.guild_id ?? msg.guild_id ?? "@me";
    const link = `https://discord.com/channels/${guildId}/${channelId}/${msg.id}`;

    switch (action) {
        case "DELETE":
            try {
                await RestAPI.del({ url: `/channels/${channelId}/messages/${msg.id}` });
            } catch {
                native.showToast?.("Failed to delete message.", "critical");
            }
            break;
        case "COPY_LINK":
            native.copyToClipboard?.(link);
            native.showToast?.("Link copied!", "success");
            break;
        case "COPY_ID":
            native.copyToClipboard?.(String(msg.id));
            native.showToast?.("Message ID copied!", "success");
            break;
        case "COPY_CONTENT":
            native.copyToClipboard?.(String(msg.content || ""));
            native.showToast?.("Message content copied!", "success");
            break;
        case "COPY_USER_ID":
            if (msg.author?.id) {
                native.copyToClipboard?.(String(msg.author.id));
                native.showToast?.("User ID copied!", "success");
            }
            break;
        case "QUOTE": {
            if (((Number(msg.flags) || 0) & 64) !== 0) {
                native.showToast?.("Cannot quote this message type", "critical");
                return;
            }
            const content = String(msg.content || "");
            if (!content) return;
            const quoted = content.split("\n").map(line => `> ${line}`).join("\n") + "\n";
            native.copyToClipboard?.(quoted);
            native.showToast?.("Copied quoted message to clipboard.", "success");
            break;
        }
        case "PIN":
            try {
                if (msg.pinned) await RestAPI.del({ url: `/channels/${channelId}/pins/${msg.id}` });
                else await RestAPI.put({ url: `/channels/${channelId}/pins/${msg.id}` });
                native.showToast?.(msg.pinned ? "Unpinned message." : "Pinned message.", "success");
            } catch {
                native.showToast?.("Cannot pin: Missing permissions", "critical");
            }
            break;
        case "REACT":
            await reactWithConfiguredEmojis(channelId, msg);
            break;
        case "OPEN_THREAD":
            if (msg.thread?.id) {
                native.openExternal?.(`discord://-/channels/${guildId}/${msg.thread.id}`);
            } else {
                native.showToast?.("This message does not have an open thread yet.", "info");
            }
            break;
        case "OPEN_TAB":
            native.openExternal?.(link);
            break;
        default:
            native.showToast?.(`Action ${action} requires native message interaction support.`, "info");
            break;
    }
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "MessageClickActions",
    description: "Customize click actions on messages.",
    tags: ["Chat", "Shortcuts"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Key", id: "1230319937155760131" },
        { name: "ZcraftElite", id: "926788037785047050" },
        { name: "omaw", id: "1155026301791514655" },
    ],
    settings,

    start() {
        const isDisabledForChannel = (channelId: string): boolean => {
            const ch = stores.channel(channelId);
            const isDM = ch?.type === 1;
            const isSystemDM = Boolean(ch?.recipients?.some((r: any) => r?.system));
            return (settings.store.disableInDms && isDM) || (settings.store.disableInSystemDms && isSystemDM);
        };
        cleanups.push(
            ui.contextMenus.add("message", {
                id: "vc-mca-quick-react",
                icon: "icons/Flash.svg",
                label: "Quick React (Configured Emoji)",
                async onClick(event) {
                    if (!event.channelId || !event.messageId) return;
                    if (isDisabledForChannel(event.channelId)) return;
                    const msg = await getContextMessage(event);
                    if (!msg) return;
                    await runConfiguredAction("REACT", event.channelId, msg);
                },
            }),
            ui.contextMenus.add("message", {
                id: "vc-mca-double-click-action",
                icon: "icons/Flash.svg",
                label: "Run Configured Double-Click Action",
                async onClick(event) {
                    if (!event.channelId || !event.messageId) return;
                    if (isDisabledForChannel(event.channelId)) return;
                    const msg = await getContextMessage(event);
                    if (!msg) return;
                    const isMe = Boolean(msg.author?.id && msg.author.id === stores.me()?.id);
                    const action = isMe ? settings.store.doubleClickAction : settings.store.doubleClickOthersAction;
                    if (action === "NONE") {
                        native.showToast?.("Double-click action is set to None.", "info");
                        return;
                    }
                    await runConfiguredAction(action, event.channelId, msg);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
