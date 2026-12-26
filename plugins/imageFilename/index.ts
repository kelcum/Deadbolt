import { definePluginSettings } from "@api/Settings";
import { MessageStore, SelectedChannelStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showFullUrl: {
        description: "Show the full URL of the image instead of just the file name. Always enabled for GIFs because they usually have no meaningful file name",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

function imageTitle(src?: string) {
    if (!src) return;
    try {
        const url = new URL(src);
        if (url.protocol !== "https:" && url.protocol !== "http:") return;
        const gifHost = /(?:^|\.)(?:tenor|giphy|imgur)\.com$/i.test(url.hostname);
        if (!gifHost && !/\.(?:png|jpe?g|gif|webp|avif)$/i.test(url.pathname)) return;
        return gifHost || settings.store.showFullUrl ? src : url.pathname.slice(url.pathname.lastIndexOf("/") + 1);
    } catch {
        return;
    }
}

definePlugin({
    name: "ImageFilename",
    description: "Show image filenames and GIF links in the message hover menu.",
    tags: ["Media", "Utility"],
    authors: [Devs.Ven],
    isVencord: true,
    settings,

    contextMenus: {
        "image-context"(children, { channelId, attachmentId }) {
            const channel = channelId || SelectedChannelStore.getChannelId();
            if (!channel || !attachmentId) return;
            for (const message of MessageStore.getMessages(channel)) {
                const file = message.attachments?.find((item: { id: string; }) => item.id === attachmentId);
                if (!file || file.spoiler || file.filename?.startsWith("SPOILER_")) continue;
                const label = imageTitle(file.url ?? file.proxy_url);
                if (!label) return;
                children.push([{
                    id: "image-filename", label, icon: "icons/Copy.svg",
                    onClick() {
                        if (copyToClipboard?.(label)) showToast?.("Copied", "success");
                    },
                }]);
                return;
            }
        },
    },

    messagePopoverButton: {
        icon: "icons/Image.svg",
        render(message) {
            const msg = message.attachments || message.embeds ? message : MessageStore.getMessage(message.channel_id, message.id);
            if (!msg) return null;
            const titles = new Set<string>();
            const sources = [
                ...(msg.attachments ?? []).map((file: { url?: string; proxy_url?: string; }) => file.url ?? file.proxy_url),
                ...(msg.embeds ?? []).map((embed: { type?: string; url?: string; image?: { url?: string; }; thumbnail?: { url?: string; }; }) =>
                    embed.type === "gifv" ? embed.url : embed.image?.url ?? embed.url ?? embed.thumbnail?.url),
            ];
            for (const src of sources) {
                const title = imageTitle(src);
                if (title) titles.add(title);
            }
            if (!titles.size) return null;
            const label = [...titles].join("\n");
            return {
                label,
                icon: "icons/Image.svg",
                onClick() {
                    if (copyToClipboard?.(label)) showToast?.("Copied", "success");
                },
            };
        },
    },

    renderMessageAccessory({ message }) {
        const images = new Map<string, string>();
        function add(src: unknown, filename?: string) {
            if (typeof src !== "string" || images.has(src) || images.size >= 10) return;
            try {
                const url = new URL(src);
                if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) return;
                const gif = /(^|\.)(tenor|giphy|imgur)\.com$/i.test(url.hostname);
                const name = filename || decodeURIComponent(url.pathname.split("/").pop() ?? "");
                if (name.startsWith("SPOILER_") || (!gif && !/\.(png|jpe?g|gif|webp|avif)$/i.test(name))) return;
                images.set(src, gif || settings.store.showFullUrl ? src : name);
            } catch {
                // Ignore malformed media URLs.
            }
        }
        for (const file of message?.attachments ?? []) {
            if (!file.spoiler) add(file.url, file.filename);
        }
        if (!message?.content?.includes("||")) {
            for (const embed of message?.embeds ?? []) {
                if (embed.type === "gifv") add(embed.url);
                else add(embed.image?.url ?? (embed.type === "image" ? embed.url : undefined));
            }
        }
        if (!images.size) return null;
        return {
            type: "row", gap: 6, wrap: true,
            children: Array.from(images.values(), (tooltip, i): Equicord.UiNode => ({
                type: "text", color: "muted", text: images.size === 1 ? "Image" : "Image " + (i + 1), tooltip,
            })),
        };
    },
});
