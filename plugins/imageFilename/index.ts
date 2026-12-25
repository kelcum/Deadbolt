import { definePluginSettings } from "@api/Settings";
import { MessageStore } from "@api/Stores";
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

definePlugin({
    name: "ImageFilename",
    description: "Show image filenames and GIF links in the message hover menu.",
    tags: ["Media", "Utility"],
    authors: [Devs.Ven],
    isVencord: true,
    settings,

    messagePopoverButton: {
        icon: "icons/Image.svg",
        render(message) {
            const msg = message.attachments || message.embeds ? message : MessageStore.getMessage(message.channel_id, message.id);
            if (!msg) return null;
            const titles = new Set<string>();
            const sources = [
                ...(msg.attachments ?? []).map((file: { url?: string; }) => file.url),
                ...(msg.embeds ?? []).map((embed: { type?: string; url?: string; image?: { url?: string; }; }) =>
                    embed.type === "gifv" ? embed.url : embed.image?.url ?? embed.url),
            ];
            for (const src of sources) {
                if (!src) continue;
                try {
                    const url = new URL(src);
                    if (url.protocol !== "https:" && url.protocol !== "http:") continue;
                    const gifHost = /(?:^|\.)(?:tenor|giphy|imgur)\.com$/i.test(url.hostname);
                    if (!gifHost && !/\.(?:png|jpe?g|gif|webp|avif)$/i.test(url.pathname)) continue;
                    titles.add(gifHost || settings.store.showFullUrl ? src : url.pathname.slice(url.pathname.lastIndexOf("/") + 1));
                } catch {
                    continue;
                }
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
});
