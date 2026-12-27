import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const YOUTUBE_EMBED_RE = /^https:\/\/(?:www\.)?youtube\.com\/embed\/([\w-]{11})(?:[?#]|$)/i;

const expandedDescriptions = new Set<string>();

const settings = definePluginSettings({
    fixBlockedEmbeds: {
        type: OptionType.BOOLEAN,
        description: "Restore videos blocked from displaying in Discord, for example by UMG",
        default: true,
        restartNeeded: true,
    },
    blockAds: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Blocks ads in YouTube embeds and WatchTogether. Video may take some seconds to load, due to YouTube's anti-ad measures",
        default: true,
        restartNeeded: true,
    },
    youtubeDescription: {
        type: OptionType.BOOLEAN,
        description: "Adds descriptions to youtube video embeds",
        default: false,
        restartNeeded: true,
    },
});

function toNocookieEmbedUrl(rawUrl: unknown): string | undefined {
    if (typeof rawUrl !== "string" || !YOUTUBE_EMBED_RE.test(rawUrl)) return;
    const parsed = URL.parse(rawUrl);
    if (!parsed) return;
    parsed.hostname = "www.youtube-nocookie.com";
    return parsed.toString();
}

function rewriteBlockedEmbeds(msg: Record<string, any>) {
    if (!settings.store.fixBlockedEmbeds || !msg || !Array.isArray(msg.embeds) || msg.embeds.length === 0) return;
    let changed = false;
    const nextEmbeds = msg.embeds.map((embed: Record<string, any>) => {
        if (!embed || typeof embed !== "object") return embed;
        let nextEmbed = embed;
        const videoUrl = toNocookieEmbedUrl(embed.video?.url);
        if (videoUrl && videoUrl !== embed.video.url) {
            nextEmbed = { ...nextEmbed, video: { ...nextEmbed.video, url: videoUrl } };
            changed = true;
        }
        const embedUrl = toNocookieEmbedUrl(embed.url);
        if (embedUrl && embedUrl !== embed.url) {
            nextEmbed = { ...nextEmbed, url: embedUrl };
            changed = true;
        }
        return nextEmbed;
    });
    if (changed) {
        return { ...msg, embeds: nextEmbeds };
    }
}

definePlugin({
    name: "BetterYouTubeEmbeds",
    description: "Block ads & bypass UMG blocks",
    tags: ["Media", "Utility"],
    searchTerms: ["YoutubeAdblock", "FixYoutubeEmbeds", "YoutubeDescription"],
    authors: [Devs.coolelectronics, Devs.ImLvna, Devs.Ven, Devs.arHSM],
    isVencord: true,
    isModified: true,
    settings,

    start() {
        if (!settings.store.youtubeDescription && !settings.store.fixBlockedEmbeds) return;
        addMessageAccessory("BetterYouTubeEmbeds", ({ message, channelId, messageId }) => {
            const patch = rewriteBlockedEmbeds(message);
            if (patch) updateMessage(channelId, messageId, { embeds: patch.embeds });
            if (!settings.store.youtubeDescription || !Array.isArray(message.embeds)) return null;
            const rows: Equicord.UiNode[] = [];
            for (const [index, embed] of message.embeds.entries()) {
                if (embed?.type !== "video") continue;
                const description = embed.rawDescription || embed.description;
                if (typeof description !== "string" || !description) continue;
                if (description.length <= 20) {
                    rows.push({ type: "text", text: description });
                    continue;
                }
                const key = `${channelId}:${messageId}:${index}`;
                const expanded = expandedDescriptions.has(key);
                rows.push({
                    type: "button",
                    id: `better-youtube-description-${messageId}-${index}`,
                    label: expanded ? "Show less" : `${Array.from(description).slice(0, 20).join("")}...`,
                    tooltip: description,
                    size: "small",
                    variant: "secondary",
                    action: key,
                });
                if (expanded) rows.push({ type: "text", text: description });
            }
            return rows;
        }, undefined, event => {
            const key = event.action;
            if (!key) return;
            const [channelId, messageId] = key.split(":");
            if (!expandedDescriptions.delete(key)) expandedDescriptions.add(key);
            updateMessage(channelId, messageId);
        });
    },

    stop() {
        removeMessageAccessory("BetterYouTubeEmbeds");
        expandedDescriptions.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            return rewriteBlockedEmbeds(data);
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            return rewriteBlockedEmbeds(data);
        },
    },
});
