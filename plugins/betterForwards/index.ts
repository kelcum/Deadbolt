import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore, UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const settings = definePluginSettings({
    resendOnFail: {
        description: "This will attempt to resend a forwarded message if the forward fails. Could cause unintentional pings or text spam. Bypasses NSFW restrictions.",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    forwardPreface: {
        description: "What should the forwarded message be prefaced with",
        type: OptionType.SELECT,
        options: [
            { label: ">", value: ">", default: true },
            { label: "-#", value: "-#" },
        ],
        hidden: (): boolean => !settings.store.resendOnFail,
    },
    dontFollowForwards: {
        hidden: true,
        displayName: "Don't Follow Forwards",
        description: "After forwarding a single message, don't jump to it. Hold shift to ignore this behavior.",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    selfForward: {
        hidden: true,
        description: "Show the current channel in the forward list popup.",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
});

interface CachedAttachment {
    id?: string;
    url: string;
}

interface CachedMessage {
    channelId: string;
    content: string;
    attachments: CachedAttachment[];
    messageReference?: Record<string, any>;
}

const cachedMessages = new Map<string, CachedMessage>();

function extractAttachments(list: unknown): CachedAttachment[] {
    if (!Array.isArray(list)) return [];
    const out: CachedAttachment[] = [];
    for (const a of list) {
        if (typeof a?.url === "string" && a.url) {
            out.push({ id: a.id != null ? String(a.id) : undefined, url: a.url });
        }
    }
    return out;
}

function cacheMessage(msg: Record<string, any>): void {
    if (typeof msg?.id !== "string") return;
    if (cachedMessages.size >= 1000 && !cachedMessages.has(msg.id)) {
        const oldest = cachedMessages.keys().next().value;
        if (oldest !== undefined) cachedMessages.delete(oldest);
    }
    const contentMessage = msg.message_snapshots?.[0]?.message ?? msg;
    const attachments = extractAttachments(contentMessage.attachments);
    cachedMessages.set(msg.id, {
        channelId: typeof msg.channel_id === "string" ? msg.channel_id : "",
        content: typeof contentMessage.content === "string" ? contentMessage.content : "",
        attachments,
        messageReference: msg.message_reference && typeof msg.message_reference === "object"
            ? msg.message_reference
            : undefined,
    });
}

function resolveOriginalMessage(channelId: string | undefined, messageId: string): CachedMessage | null {
    const stored = channelId ? MessageStore.getMessage(channelId, messageId) : undefined;
    if (stored) {
        const contentMessage = stored.message_snapshots?.[0]?.message ?? stored;
        return {
            channelId: String(stored.channel_id ?? channelId ?? ""),
            content: typeof contentMessage.content === "string" ? contentMessage.content : "",
            attachments: extractAttachments(contentMessage.attachments),
            messageReference: stored.message_reference,
        };
    }
    return cachedMessages.get(messageId) ?? null;
}

migratePluginSettings("BetterForwards", "ForwardAnywhere");
definePlugin({
    name: "BetterForwards",
    description: "Message forward utilities including NSFW bypass and UI improvements.",
    authors: [Devs.thororen, Devs.sadan, Devs.nin0dev, EquicordDevs.VillainsRule, Devs.Davri],
    searchTerms: ["selfForward", "betterForwardMeta"],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        addMessageAccessory("BetterForwards", ({ message, channel }) => {
            const ref = message.message_reference;
            if (ref?.type !== 1 || !ref.channel_id || !/^\d{1,20}$/.test(ref.message_id)) return null;

            const source = ChannelStore.getChannel(ref.channel_id);
            const guildId = ref.guild_id ?? source?.guild_id;
            const targetGuild = channel?.guild_id ?? message.guild_id;
            const guild = guildId && guildId !== targetGuild ? GuildStore.getGuild(guildId) : null;
            const recipient = !guildId && source?.type === 1
                ? source.recipients?.[0] ?? UserStore.getUser(source.recipient_ids?.[0] ?? "")
                : null;
            const name = guildId
                ? source?.name ? `#${source.name}` : "Unknown channel"
                : source?.name || recipient?.global_name || recipient?.username || "Direct message";
            const sent = new Date(timestampFromSnowflake(ref.message_id));
            const children: Equicord.UiNode[] = [];
            if (guildId && guildId !== targetGuild) {
                const icon = guild?.icon;
                children.push({
                    type: "button", id: "forward-guild", action: `server:${guildId}`, label: guild?.name || "View server",
                    image: icon ? `https://cdn.discordapp.com/icons/${guildId}/${icon}.${icon.startsWith("a_") ? "gif" : "webp"}?size=64` : undefined,
                    imageSize: 18, size: "small", variant: "secondary",
                });
            }
            children.push({
                type: "row", gap: 4, action: `${guildId ?? ""}:${ref.channel_id}:${ref.message_id}`,
                children: [
                    { type: "text", text: name, size: 12, color: "link" },
                    { type: "text", text: sent.toLocaleString(), size: 12, color: "muted" },
                ],
            });
            return {
                type: "row",
                gap: 6,
                align: "center",
                wrap: true,
                children,
            };
        }, undefined, async event => {
            if (event.action?.startsWith("server:")) {
                const id = event.action.slice(7);
                if (!/^\d{1,20}$/.test(id)) return;
                const guild = GuildStore.getGuild(id) ?? await RestAPI.get<Record<string, any>>({ url: `/guilds/${id}/preview` })
                    .then(response => response.body).catch(() => null);
                if (!guild?.name) {
                    showToast?.("Server preview unavailable.", "info");
                    return;
                }
                const children: Equicord.UiNode[] = [];
                if (guild.icon) children.push({ type: "image", src: `https://cdn.discordapp.com/icons/${id}/${guild.icon}.webp?size=128`, size: 64, radius: 16 });
                if (guild.description) children.push({ type: "text", text: guild.description });
                const members = guild.member_count ?? guild.approximate_member_count;
                if (members != null) children.push({ type: "text", text: `${members} members`, color: "muted" });
                children.push({ type: "text", text: `Server ID: ${id}`, color: "muted" });
                openModal({ title: guild.name, body: { type: "stack", gap: 6, children } });
                return;
            }
            const [guild, channel, message] = (event.action ?? "").split(":");
            if (channel && message) openChannel?.(channel, guild || null, message);
        });
    },

    stop() {
        removeMessageAccessory("BetterForwards");
        cachedMessages.clear();
    },

    gateway: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            cacheMessage(msg);
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            cacheMessage(msg);
        },
    },

    onBeforeRestRequest(req) {
        if (!settings.store.resendOnFail) return;
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        const urlMatch = req.url.match(/^\/channels\/(\d+)\/messages(?:\?|$)/);
        if (!urlMatch) return;
        const destChannelId = urlMatch[1];

        const ref = req.body.message_reference;
        if (!ref || ref.type !== 1 || typeof ref.message_id !== "string") return;

        const sourceChannelId = typeof ref.channel_id === "string" ? ref.channel_id : undefined;
        const sourceChannel = sourceChannelId ? ChannelStore.getChannel(sourceChannelId) : undefined;
        const destChannel = ChannelStore.getChannel(destChannelId);
        if (!sourceChannel?.nsfw || destChannel?.nsfw) return;

        const orig = resolveOriginalMessage(sourceChannelId, ref.message_id);
        if (!orig) return;

        const preface = settings.store.forwardPreface === "-#" ? "-#" : ">";
        const newLine = `\n${preface} `;
        const trimmedContent = orig.content.trim();
        const originRef = sourceChannelId || orig.channelId || destChannelId;
        const prefix = `${newLine}*Forwarded from <#${originRef}>*${newLine}${trimmedContent.replaceAll("\n", newLine)}`;
        const additionalMessage = typeof req.body.content === "string" ? req.body.content.trim() : "";
        const suffix = additionalMessage ? `\n${additionalMessage}` : "";

        const onlyAttachmentIdsRaw = req.body.forward_only?.only_attachment_ids ?? ref.forward_only?.only_attachment_ids;
        const onlyAttachmentIds = Array.isArray(onlyAttachmentIdsRaw)
            ? new Set(onlyAttachmentIdsRaw.map(String))
            : null;
        const selectedAttachments = (onlyAttachmentIds
            ? orig.attachments.filter(a => a.id !== undefined && onlyAttachmentIds.has(a.id))
            : orig.attachments
        ).map(a => a.url);

        if (!trimmedContent && selectedAttachments.length === 0 && !additionalMessage) return;

        delete req.body.message_reference;
        delete req.body.forward_only;
        if (selectedAttachments.length > 0) {
            const chunkSize = 5;
            const firstGroup = selectedAttachments.slice(0, chunkSize);
            let firstText = `${prefix}${newLine}Attachments:${newLine}${firstGroup.join(newLine)}`;
            if (selectedAttachments.length <= chunkSize) firstText += suffix;
            req.body.content = firstText;

            for (let i = chunkSize; i < selectedAttachments.length; i += chunkSize) {
                const group = selectedAttachments.slice(i, i + chunkSize);
                let chunkText = `${newLine}${group.join(newLine)}`;
                if (i + chunkSize >= selectedAttachments.length) chunkText += suffix;
                void RestAPI.post({
                    url: `/channels/${destChannelId}/messages`,
                    body: { content: chunkText },
                }).catch(() => { });
            }
        } else {
            req.body.content = prefix + suffix;
        }
    },
});
