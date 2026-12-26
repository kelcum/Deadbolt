import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { linkedChannel, messageLinks } from "@utils/messageLinks";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const TENOR_RE = /^https:\/\/(?:www\.)?tenor\.com\//;
const MAX_CACHE = 300;

interface CachedLinkedMsg {
    sources: Set<string>;
    authorName: string;
    authorAvatar?: string;
    content: string;
    timestamp?: string;
    images: string[];
    guildId: string;
    channelId: string;
    messageId: string;
    authorId?: string;
    attachmentsCount: number;
    embedsCount: number;
    requiresRich: boolean;
}

const messageCache = new Map<string, CachedLinkedMsg>();
const inFlight = new Map<string, Promise<CachedLinkedMsg | undefined>>();

function clearCache() {
    inFlight.clear();
    messageCache.clear();
}

function parseIdList(): Set<string> {
    const out = new Set<string>();
    for (const part of settings.store.idList.split(/[,\n]/)) {
        const s = part.trim();
        if (s) out.add(s);
    }
    return out;
}

function isAllowed(guildId: string, channelId: string, linkingAuthorId?: string): boolean {
    const ids = parseIdList();
    const matched = ids.has(guildId) || ids.has(channelId) || (linkingAuthorId ? ids.has(linkingAuthorId) : false);
    return settings.store.listMode === "whitelist" ? matched : !matched;
}

function noContent(attachments: number, embeds: number): string {
    if (!attachments && !embeds) return "(no text content)";
    if (!attachments) return `[no content, ${embeds} embed${embeds !== 1 ? "s" : ""}]`;
    if (!embeds) return `[no content, ${attachments} attachment${attachments !== 1 ? "s" : ""}]`;
    return `[no content, ${attachments} attachment${attachments !== 1 ? "s" : ""} and ${embeds} embed${embeds !== 1 ? "s" : ""}]`;
}

function toCachedMessage(msg: Record<string, any>, fallbackGuildId: string, fallbackChannelId: string): CachedLinkedMsg {
    const author = msg.author ?? {};
    const attachments: Record<string, any>[] = Array.isArray(msg.attachments) ? msg.attachments : [];
    const embeds: Record<string, any>[] = Array.isArray(msg.embeds) ? msg.embeds : [];
    const components: unknown[] = Array.isArray(msg.components) ? msg.components : [];

    const media = attachments.filter(a =>
        !a?.filename?.startsWith("SPOILER_") && (a?.content_type?.startsWith?.("image/") || /\.(png|jpe?g|gif|webp)$/i.test(a?.filename ?? "")),
    );
    for (const embed of embeds) {
        if (embed?.type === "image" || (embed?.type === "gifv" && !TENOR_RE.test(embed.url ?? ""))) {
            const image = embed.image ?? embed.thumbnail;
            if (image) media.push(image);
        }
    }
    const images = new Set<string>();
    for (const image of media) {
        const src = image.proxy_url ?? image.proxyURL ?? image.url;
        if (typeof src !== "string" || !/^https:\/\/(?:media\.discordapp\.net\/|cdn\.discordapp\.com\/attachments\/)/.test(src)) continue;
        if (!src.includes("/SPOILER_")) images.add(src);
        if (images.size === 10) break;
    }

    const requiresRich = components.length > 0
        || attachments.some(a => !a?.content_type?.startsWith?.("image/"))
        || embeds.some(e => e?.type !== "image" && (e?.type !== "gifv" || TENOR_RE.test(String(e?.url ?? ""))));

    return {
        sources: new Set(),
        authorName: author.global_name || author.username || "Unknown User",
        authorAvatar: author.id && author.avatar
            ? `https://cdn.discordapp.com/avatars/${author.id}/${author.avatar}.${String(author.avatar).startsWith("a_") ? "gif" : "png"}`
            : undefined,
        content: typeof msg.content === "string" ? msg.content.replace(/\|\|[\s\S]*?(?:\|\||$)/g, "[spoiler]") : "",
        timestamp: typeof msg.timestamp === "string" ? msg.timestamp : undefined,
        images: [...images],
        guildId: typeof msg.guild_id === "string" ? msg.guild_id : fallbackGuildId,
        channelId: typeof msg.channel_id === "string" ? msg.channel_id : fallbackChannelId,
        messageId: String(msg.id),
        authorId: typeof author.id === "string" ? author.id : undefined,
        attachmentsCount: attachments.length,
        embedsCount: embeds.length,
        requiresRich,
    };
}

function storeCachedMessage(entry: CachedLinkedMsg): void {
    const key = `${entry.channelId}:${entry.messageId}`;
    if (!messageCache.has(key) && messageCache.size >= MAX_CACHE) {
        const oldest = messageCache.keys().next().value;
        if (oldest !== undefined) messageCache.delete(oldest);
    }
    messageCache.set(key, entry);
}

function channelLocationLabel(guildId: string, channelId: string): string {
    const ch = ChannelStore.getChannel(channelId);
    if (ch?.type === 1) return "Direct Message";
    if (ch?.type === 3) return ch.name ? `Group DM - ${ch.name}` : "Group DM";
    const resolvedGuildId = ch?.guild_id ?? (guildId !== "@me" ? guildId : undefined);
    const guild = resolvedGuildId ? GuildStore.getGuild(resolvedGuildId) : undefined;
    if (guild?.name && ch?.name) return `${guild.name} - #${ch.name}`;
    if (ch?.name) return `Server - #${ch.name}`;
    return guildId === "@me" ? "Direct Message" : `Jump to message #${channelId}`;
}

function resolveLink(channelId: string, messageId: string, authorId: string) {
    const channel = linkedChannel(channelId);
    if (!channel || !isAllowed(channel.guild_id ?? "@me", channelId, authorId)) return;
    const key = channelId + ":" + messageId;
    const cached = messageCache.get(key);
    if (cached) return cached;
    const stored = MessageStore.getMessage(channelId, messageId);
    if (stored) {
        if (stored.deleted) return;
        const entry = toCachedMessage(stored, channel.guild_id ?? "@me", channelId);
        storeCachedMessage(entry);
        return entry;
    }
    const pending = inFlight.get(key);
    if (pending) return pending;
    const request: Promise<CachedLinkedMsg | undefined> = RestAPI.get<any[]>({
        url: `/channels/${channelId}/messages`,
        query: { limit: 1, around: messageId },
    }).then(({ body }) => {
        if (inFlight.get(key) !== request || !Array.isArray(body)) return;
        const found = body.find(m => m?.id === messageId && m.channel_id === channelId);
        if (!found || !linkedChannel(channelId)) return;
        const entry = toCachedMessage(found, channel.guild_id ?? "@me", channelId);
        storeCachedMessage(entry);
        return entry;
    }).catch(() => undefined).finally(() => {
        if (inFlight.get(key) === request) inFlight.delete(key);
    });
    inFlight.set(key, request);
    return request;
}

function invalidate(channelId: string, id: string) {
    const key = channelId + ":" + id;
    inFlight.delete(key);
    const entry = messageCache.get(key);
    if (!entry) return;
    messageCache.delete(key);
    for (const source of entry.sources) refreshMessageAccessories(source);
}

const settings = definePluginSettings({
    messageBackgroundColor: {
        onChange: () => refreshMessageAccessories(),
        description: "Background color for messages in rich embeds",
        type: OptionType.BOOLEAN,
        default: false,
    },
    automodEmbeds: {
        onChange: () => refreshMessageAccessories(),
        description: "Use automod embeds instead of rich embeds (smaller but less info)",
        type: OptionType.SELECT,
        default: "never",
        options: [
            { label: "Always use automod embeds", value: "always" },
            { label: "Prefer automod embeds, but use rich embeds if some content can't be shown", value: "prefer" },
            { label: "Never use automod embeds", value: "never", default: true },
        ],
    },
    listMode: {
        onChange: () => refreshMessageAccessories(),
        description: "Whether to use ID list as blacklist or whitelist",
        type: OptionType.SELECT,
        default: "blacklist",
        options: [
            { label: "Blacklist", value: "blacklist", default: true },
            { label: "Whitelist", value: "whitelist" },
        ],
    },
    idList: {
        onChange: () => refreshMessageAccessories(),
        displayName: "ID List",
        description: "Guild/channel/user IDs to blacklist or whitelist (separate with comma)",
        type: OptionType.STRING,
        default: "",
        multiline: true,
    },
    clearMessageCache: {
        type: OptionType.COMPONENT,
        description: "Clear the linked message cache",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [
                {
                    type: "button",
                    id: "mle-clear",
                    label: `Clear the linked message cache (${messageCache.size})`,
                    icon: "icons/Trash.svg",
                    variant: "secondary",
                    size: "small",
                    action: "clear",
                },
            ],
        }),
        onAction: action => {
            if (action === "clear") {
                clearCache();
                refreshMessageAccessories();
            }
        },
    },
});

definePlugin({
    name: "MessageLinkEmbeds",
    description: "Adds a preview to messages that link another message",
    authors: [Devs.TheSun, Devs.Ven, Devs.RyanCaoDev],
    isVencord: true,
    tags: ["Chat", "Appearance"],
    settings,

    start() {
        addMessageAccessory("MessageLinkEmbeds", async ({ message, messageId, channelId }) => {
            if (typeof message.content !== "string" || !message.author) return null;
            const links = messageLinks(message.content);
            links.delete(messageId);
            if (!links.size) return null;
            const previews = await Promise.all(Array.from(links, ([id, channel]) => resolveLink(channel, id, message.author.id)));
            const source = MessageStore.getMessage(channelId, messageId);
            if (!source || source.content !== message.content || source.deleted) return null;
            const nodes: Equicord.UiNode[] = [];
            const { automodEmbeds, messageBackgroundColor } = settings.store;
            for (const entry of previews) {
                if (!entry || !linkedChannel(entry.channelId) || !isAllowed(entry.guildId, entry.channelId, source.author?.id)) continue;
                const key = entry.channelId + ":" + entry.messageId;
                if (messageCache.get(key) !== entry) continue;
                if (entry.sources.size >= MAX_CACHE) entry.sources.delete(entry.sources.values().next().value!);
                entry.sources.add(messageId);
                const compact = automodEmbeds === "always" || (automodEmbeds === "prefer" && !entry.requiresRich);
                const author: Equicord.UiNode[] = [];
                if (!compact) author.push({ type: "avatar", userId: entry.authorId, name: entry.authorName, src: entry.authorAvatar, size: 24 });
                author.push({ type: "text", text: entry.authorName, weight: 600, size: 14 });
                if (entry.timestamp) author.push({ type: "text", text: entry.timestamp.slice(0, 16).replace("T", " "), color: "muted", size: 12 });
                const children: Equicord.UiNode[] = [
                    { type: "row", gap: 6, children: author },
                    { type: "text", text: entry.content || noContent(entry.attachmentsCount, entry.embedsCount), size: compact ? 13 : 14 },
                ];
                for (const src of entry.images) children.push({ type: "image", src, width: compact ? 180 : 300 });
                children.push({
                    type: "row", gap: 4, action: openChannel ? key : undefined,
                    children: [
                        { type: "icon", icon: "icons/Link.svg", size: 13 },
                        { type: "text", text: channelLocationLabel(entry.guildId, entry.channelId), color: "link", size: 12 },
                    ],
                });
                nodes.push(compact || !messageBackgroundColor
                    ? { type: "stack", gap: compact ? 2 : 5, children }
                    : { type: "card", gap: 5, children });
            }
            return nodes;
        }, 4, ({ action, channelId, messageId }) => {
            if (!action || !channelId || !messageId) return;
            const target = messageCache.get(action);
            const source = MessageStore.getMessage(channelId, messageId);
            if (!target || !source || !linkedChannel(target.channelId) || !isAllowed(target.guildId, target.channelId, source.author?.id)) return;
            if (messageLinks(source.content ?? "").get(target.messageId) !== target.channelId) return;
            openChannel?.(target.channelId, target.guildId === "@me" ? null : target.guildId, target.messageId);
        });
    },

    stop() {
        removeMessageAccessory("MessageLinkEmbeds");
        clearCache();
    },

    gateway: {
        READY: clearCache,
        MESSAGE_UPDATE(data) {
            invalidate(data.channel_id, data.id);
        },
        MESSAGE_DELETE(data) {
            invalidate(data.channel_id, data.id);
        },
        MESSAGE_DELETE_BULK(data) {
            if (Array.isArray(data.ids)) for (const id of data.ids) invalidate(data.channel_id, id);
        },
    },
});
