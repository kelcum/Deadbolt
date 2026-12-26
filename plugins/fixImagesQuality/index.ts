import { updateMessage } from "@api/MessageUpdater";
import { MessageStore } from "@api/Stores";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    originalImagesInChat: {
        type: OptionType.BOOLEAN,
        description: "Also load the original image in Chat. WARNING: Animated images will always animate and may cause lag.",
        default: false,
    },
});

const PIXEL_LIMIT = 2000 * 1200;

function upgradeImageUrl(rawUrl: unknown, width?: number, height?: number): string | null {
    if (typeof rawUrl !== "string" || !rawUrl.startsWith("https://")) return null;
    try {
        const url = new URL(rawUrl);
        if (!["media.discordapp.net", "cdn.discordapp.com"].includes(url.hostname) || !url.pathname.startsWith("/attachments/")) return null;
        if (settings.store.originalImagesInChat) {
            url.hostname = "cdn.discordapp.com";
            url.searchParams.delete("width");
            url.searchParams.delete("height");
            url.searchParams.delete("quality");
            url.searchParams.set("animated", "true");
            return url.toString();
        }
        if (typeof width === "number" && typeof height === "number" && width > 0 && height > 0) {
            if (url.searchParams.get("animated") !== "false") url.searchParams.set("animated", "true");
            else if (/\.gif$/i.test(url.pathname)) url.searchParams.set("format", "webp");
            const pixels = width * height;
            if (pixels <= PIXEL_LIMIT) {
                url.searchParams.delete("width");
                url.searchParams.delete("height");
                url.searchParams.set("quality", "lossless");
            } else {
                const scale = Math.sqrt(pixels / PIXEL_LIMIT);
                url.searchParams.set("width", String(Math.round(width / scale)));
                url.searchParams.set("height", String(Math.round(height / scale)));
            }
            return url.toString();
        }
    } catch {
        return null;
    }
    return null;
}

function imagePatch(msg: Record<string, any>) {
    if (!msg || typeof msg !== "object") return;
    const patch: Record<string, any> = {};
    if (Array.isArray(msg.attachments)) {
        for (const [index, att] of msg.attachments.entries()) {
            if (!att) continue;
            const isImage =
                (typeof att.content_type === "string" && att.content_type.startsWith("image/")) ||
                (typeof att.content_type !== "string" && /\.(png|jpe?g|gif|webp|avif)(?:$|\?)/i.test(att.filename ?? att.url ?? ""));
            if (!isImage) continue;
            const next = upgradeImageUrl(att.proxy_url, att.width, att.height);
            if (next && next !== att.proxy_url) {
                patch.attachments ??= [...msg.attachments];
                patch.attachments[index] = { ...att, proxy_url: next };
            }
        }
    }
    if (Array.isArray(msg.embeds)) {
        for (const [index, embed] of msg.embeds.entries()) {
            for (const key of ["image", "thumbnail"]) {
                const media = embed?.[key];
                if (!media?.proxy_url) continue;
                const next = upgradeImageUrl(media.proxy_url, media.width, media.height);
                if (next && next !== media.proxy_url) {
                    patch.embeds ??= [...msg.embeds];
                    patch.embeds[index] = { ...patch.embeds[index], [key]: { ...media, proxy_url: next } };
                }
            }
        }
    }
    if (msg.referenced_message && typeof msg.referenced_message === "object") {
        const changes = imagePatch(msg.referenced_message);
        if (changes) patch.referenced_message = { ...msg.referenced_message, ...changes };
    }
    if (Array.isArray(msg.message_snapshots)) {
        for (const [index, snap] of msg.message_snapshots.entries()) {
            const changes = imagePatch(snap?.message);
            if (!changes) continue;
            patch.message_snapshots ??= [...msg.message_snapshots];
            patch.message_snapshots[index] = { ...snap, message: { ...snap.message, ...changes } };
        }
    }
    if (Object.keys(patch).length) return patch;
}

function upgradeMessage(message: Record<string, any>) {
    const patch = imagePatch(message);
    if (patch) return { ...message, ...patch };
}

definePlugin({
    name: "FixImagesQuality",
    description: "Improves quality of images by loading them at their original resolution",
    authors: [Devs.Nuckyz, Devs.Ven],
    isVencord: true,
    tags: ["Media", "Appearance"],
    settings,

    gateway: {
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            for (const message of MessageStore.getMessages(channelId)) {
                const patch = imagePatch(message);
                if (patch) updateMessage(channelId, message.id, patch);
            }
        },
    },
    gatewayBefore: {
        MESSAGE_CREATE: upgradeMessage,
        MESSAGE_UPDATE: upgradeMessage,
    },

    renderMessageAccessory({ message, channelId, messageId }) {
        const patch = imagePatch(message);
        if (patch) updateMessage(channelId, messageId, patch);
        return null;
    },
});
