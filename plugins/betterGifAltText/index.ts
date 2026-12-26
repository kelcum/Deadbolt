import { MessageStore } from "@api/Stores";
import { updateMessage } from "@api/MessageUpdater";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

function altFromUrl(url: unknown): string | null {
    if (typeof url !== "string" || !url) return null;
    let cleaned = url.split("?")[0].split("#")[0];
    try {
        cleaned = decodeURI(cleaned);
    } catch { }

    let name = cleaned
        .slice(cleaned.lastIndexOf("/") + 1)
        .replace(/\.(gif|mp4|webm|webp)$/i, "")
        .replace(/\d/g, "")
        .split(/[,\-_ ]+/g)
        .filter(Boolean)
        .slice(0, 20)
        .join(" ");

    if (name.length > 300) {
        name = name.slice(0, 300) + "...";
    }

    return name ? `GIF - ${name}` : null;
}

function gifPatch(msg: Record<string, any>) {
    const patch: Record<string, any[]> = {};
    if (Array.isArray(msg?.attachments)) {
        for (const [index, att] of msg.attachments.entries()) {
            if (!att || (att.description && att.description !== "GIF")) continue;
            const isGif = att.content_type ? att.content_type === "image/gif"
                : /\.gif(?:$|[?#])/i.test(att.filename || att.url || att.proxy_url || "");
            if (!isGif) continue;
            const description = altFromUrl(att.url || att.proxy_url || att.filename);
            if (!description) continue;
            patch.attachments ??= [...msg.attachments];
            patch.attachments[index] = { ...att, description };
        }
    }
    if (Array.isArray(msg?.embeds)) {
        for (const [index, emb] of msg.embeds.entries()) {
            if (!emb || (emb.title && emb.title !== "GIF")) continue;
            const isGif = emb.type === "gifv"
                || (emb.type === "image" && /\.gif(?:$|[?#])/i.test(emb.image?.url || emb.url || ""));
            if (!isGif) continue;
            const title = altFromUrl(emb.url || emb.video?.url || emb.image?.url || emb.thumbnail?.url);
            if (!title) continue;
            patch.embeds ??= [...msg.embeds];
            patch.embeds[index] = { ...emb, title };
        }
    }
    if (Array.isArray(msg?.message_snapshots)) {
        for (const [index, snap] of msg.message_snapshots.entries()) {
            if (!snap?.message) continue;
            const changes = gifPatch(snap.message);
            if (!changes) continue;
            patch.message_snapshots ??= [...msg.message_snapshots];
            patch.message_snapshots[index] = { ...snap, message: { ...snap.message, ...changes } };
        }
    }
    return patch.attachments || patch.embeds || patch.message_snapshots ? patch : undefined;
}

function improveGifAlt(msg: Record<string, any>) {
    const patch = gifPatch(msg);
    if (patch) return { ...msg, ...patch };
}

definePlugin({
    name: "BetterGifAltText",
    description: "Change GIF alt text from simply being 'GIF' to containing the gif tags / filename",
    authors: [Devs.Ven],
    isVencord: true,
    tags: ["Media", "Accessibility", "Customisation"],

    gateway: {
        "equicord:messages-loaded"({ channelId }: { channelId: string }) {
            for (const message of MessageStore.getMessages(channelId, 256)) {
                const patch = gifPatch(message);
                if (patch) updateMessage(channelId, message.id, patch);
            }
        },
    },
    gatewayBefore: {
        MESSAGE_CREATE: improveGifAlt,
        MESSAGE_UPDATE: improveGifAlt,
    },

    renderMessageAccessory({ message, channelId, messageId }) {
        const patch = gifPatch(message);
        if (patch) updateMessage(channelId, messageId, patch);
        return null;
    },
});
