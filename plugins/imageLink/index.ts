import { updateMessage } from "@api/MessageUpdater";
import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const SIMPLE_EMBED_TYPES = new Set(["image", "gifv", "video"]);
const SINGLE_URL_RE = /^https?:\/\/\S+$/i;
const IMAGE_URL_RE = /^https?:\/\/\S+\.(?:png|jpe?g|gif|webp|avif)(?:\?\S*)?$/i;

function keepImageLinkVisible(msg: Record<string, any>, partial: boolean) {
    if (!msg || typeof msg !== "object") return;
    if (msg.embeds === undefined && msg.content === undefined) return;
    const cached = partial && msg.channel_id && msg.id && (msg.content === undefined || msg.embeds === undefined)
        ? MessageStore.getMessage(String(msg.channel_id), String(msg.id)) : undefined;
    const content = msg.content === undefined ? cached?.content : msg.content;
    if (typeof content !== "string" || content.endsWith("\u200b")) return;

    const trimmed = content.trim();
    const tokens = trimmed ? trimmed.split(/\s+/) : [];
    const embeds = msg.embeds === undefined
        ? cached?.embeds?.filter((embed: { url?: string; }) => embed.url && tokens.includes(embed.url))
        : msg.embeds;
    if (!Array.isArray(embeds) || !embeds.length) return;
    const onlyLinks = tokens.length > 0 && tokens.every(tok => SINGLE_URL_RE.test(tok));
    const hasInlineEmbed = embeds.some(e => SIMPLE_EMBED_TYPES.has(String(e?.type ?? "")));
    if (!IMAGE_URL_RE.test(trimmed) && !(hasInlineEmbed && onlyLinks)) return;

    // Discord hides message text when content equals the sole inline media embed URL;
    // appending a zero-width space keeps the link visibly rendered above the embed.
    msg.content = `${content}\u200b`;
    return msg;
}

definePlugin({
    name: "ImageLink",
    description: "Never hide image links in messages, even if it's the only content",
    authors: [Devs.Kyuuhachi, Devs.Sqaaakoi],
    isVencord: true,
    tags: ["Media", "Appearance"],

    gateway: {
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            if (!channelId) return;
            for (const msg of MessageStore.getMessages(channelId, 256)) {
                if (msg?.id && keepImageLinkVisible(msg, false)) {
                    updateMessage(channelId, msg.id, { content: msg.content });
                }
            }
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            return keepImageLinkVisible(msg, false);
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            return keepImageLinkVisible(msg, true);
        },
    },
});
