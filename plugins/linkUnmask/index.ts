import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const MASKED_RE = /\[([^[\]]+)\]\(\s*<?(https?:\/\/[^\s)>]+)>?(?:\s+"[^"]*")?\s*\)/g;

const settings = definePluginSettings({
    fullUrl: {
        type: OptionType.BOOLEAN,
        description: "Show the whole address instead of just the site.",
        default: false,
    },
    onlyMismatched: {
        type: OptionType.BOOLEAN,
        description: "Skip links whose text already names the site they go to.",
        default: true,
    }
});

function unmask(content: string) {
    const { fullUrl, onlyMismatched } = settings.store;
    const links = new Map<string, string>();
    for (const [, text, href] of content.matchAll(MASKED_RE)) {
        const url = URL.parse(href);
        if (!url) continue;
        const host = url.hostname.replace(/^www\./, "");
        if (onlyMismatched && text.toLowerCase().includes(host)) continue;
        links.set(text.trim(), fullUrl ? url.href : host);
    }
    return [...links];
}

definePlugin({
    name: "LinkUnmask",
    description: "Shows where each masked link really goes under the message, so link text can't hide the destination.",
    tags: ["Privacy", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    renderMessageAccessory({ message }) {
        const links = unmask(message.content ?? "");
        if (!links.length) return null;
        return {
            type: "stack",
            gap: 2,
            children: links.map(([text, target]) => ({ type: "text", text: `${text} goes to ${target}`, size: 13, color: "muted" })),
        };
    },
});
