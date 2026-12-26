import { definePluginSettings } from "@api/Settings";
import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { RestAPI } from "@api/RestAPI";
import { MessageStore, RelationshipStore } from "@api/Stores";
import { linkedChannel, messageLinks } from "@utils/messageLinks";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

interface Target {
    channelId: string;
    sources: Set<string>;
    pending?: boolean;
    preview?: Record<string, any>;
}

const targets = new Map<string, Target>();

function invalidate(id: string) {
    const target = targets.get(id);
    if (!target) return;
    targets.delete(id);
    for (const source of target.sources) refreshMessageAccessories(source);
}

const settings = definePluginSettings({
    onLink: {
        description: "Show tooltip when hovering over message links",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: () => refreshMessageAccessories(),
    },
    onReply: {
        description: "Show tooltip when hovering over message replies",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: () => refreshMessageAccessories(),
    },
    onForward: {
        description: "Show tooltip when hovering over forwarded messages",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: () => refreshMessageAccessories(),
    },
    display: {
        description: "Display style",
        type: OptionType.SELECT,
        default: "auto",
        onChange: () => refreshMessageAccessories(),
        options: [
            { label: "Same as message", value: "auto", default: true },
            { label: "Compact", value: "compact" },
            { label: "Cozy", value: "cozy" },
        ],
    },
});

function previewText(msg: Record<string, any>, compact: boolean, fallback?: string) {
    if (msg.deleted || (msg.author?.id && RelationshipStore.getRelationship(msg.author.id)?.type === 2)) return;
    const author = msg.author?.global_name || msg.author?.username || fallback;
    const text = String(msg.content || "").replace(/\|\|[\s\S]*?(?:\|\||$)/g, "[spoiler]").trim()
        || (msg.attachments?.length ? "Attachment" : msg.embeds?.length ? "Embed" : "No text");
    const body = compact ? text.replace(/\s+/g, " ") : text;
    const tooltip = author ? author + (compact ? ": " : "\n") + body : body;
    return tooltip.length > 500 ? tooltip.slice(0, 499) + "…" : tooltip;
}

definePlugin({
    name: "MessageLinkTooltip",
    description: "Adds a tooltip with a message preview when hovering over message links, replies, and forwarded messages.",
    tags: ["Appearance", "Chat"],
    authors: [Devs.Kyuuhachi],
    settings,

    start() {
        addMessageAccessory("MessageLinkTooltip", ({ message, messageId, channelId }) => {
            const { onLink, onReply, onForward, display } = settings.store;
            const links = messageLinks(onLink ? message.content ?? "" : "");
            const ref = message.message_reference;
            const forward = ref?.type === 1 || !!message.message_snapshots?.length;
            if (ref?.message_id && (forward ? onForward : onReply))
                links.set(ref.message_id, ref.channel_id ?? channelId);
            links.delete(messageId);
            const inline = !ref?.message_id && (forward ? onForward : onReply)
                && (forward ? message.message_snapshots?.[0]?.message : message.referenced_message);
            if (!inline && !links.size) return null;
            const compact = display === "compact" || (display === "auto" && equicord.userSettings.getSetting("textAndImages", "messageDisplayCompact"));
            const children: Equicord.UiNode[] = [];
            if (inline && (forward || !ref?.channel_id || ref.channel_id === channelId || linkedChannel(ref.channel_id))) {
                const tooltip = previewText(inline, compact);
                if (tooltip) children.push({ type: "icon", size: 15, color: "muted", tooltip, icon: "icons/Chat.svg" });
            }
            for (const [id, channel] of links) {
                if (channel !== channelId && !linkedChannel(channel)) continue;
                const reference = id === ref?.message_id && channel === (ref.channel_id ?? channelId);
                const attached = reference && (forward ? message.message_snapshots?.[0]?.message : message.referenced_message);
                let target = targets.get(id);
                if (!target || target.channelId !== channel) {
                    if (targets.size >= 300) targets.delete(targets.keys().next().value!);
                    target = { channelId: channel, sources: new Set() };
                    targets.set(id, target);
                }
                if (target.sources.size >= 300) target.sources.delete(target.sources.values().next().value!);
                target.sources.add(messageId);
                const msg = MessageStore.getMessage(channel, id) ?? target.preview ?? attached;
                const tooltip = msg ? previewText(msg, compact, forward && reference ? "Forwarded message" : "Unknown User") : target.pending ? "Loading..." : "Preview message";
                if (!tooltip) continue;
                children.push({
                    type: "icon", size: 15, color: "muted", tooltip,
                    icon: reference ? "icons/Chat.svg" : "icons/Link.svg",
                    hoverMessageId: msg ? undefined : id,
                });
            }
            return children.length ? { type: "row", gap: 6, children } : null;
        });
    },

    stop() {
        removeMessageAccessory("MessageLinkTooltip");
        targets.clear();
    },

    gateway: {
        READY() {
            targets.clear();
        },
        USER_SETTINGS_PROTO_UPDATE() {
            if (settings.store.display === "auto" && targets.size) refreshMessageAccessories();
        },
        MESSAGE_UPDATE(data) {
            invalidate(data.id);
        },
        MESSAGE_DELETE(data) {
            invalidate(data.id);
        },
        MESSAGE_DELETE_BULK(data) {
            if (Array.isArray(data.ids)) for (const id of data.ids) invalidate(id);
        },
        async "equicord:message-link-hover"({ messageId }: { messageId: string; }) {
            const target = targets.get(messageId);
            if (!target || target.pending || target.preview) return;
            target.pending = true;
            for (const source of target.sources) refreshMessageAccessories(source);
            try {
                for (let attempt = 0; attempt < 3; attempt++) {
                    if (targets.get(messageId) !== target || !linkedChannel(target.channelId)) return;
                    try {
                        const { body } = await RestAPI.get<any[]>({
                            url: "/channels/" + target.channelId + "/messages",
                            query: { limit: 1, around: messageId },
                        });
                        if (!Array.isArray(body) || !linkedChannel(target.channelId)) return;
                        target.preview = body.find(m => m?.id === messageId && m.channel_id === target.channelId);
                        return;
                    } catch (error) {
                        const status = (error as { status?: number }).status;
                        if (status && status < 500) return;
                    }
                }
            } finally {
                target.pending = false;
                if (targets.get(messageId) === target) {
                    for (const source of target.sources) refreshMessageAccessories(source);
                }
            }
        },
    },
});
