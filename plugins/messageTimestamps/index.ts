import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const settings = definePluginSettings({
    showRelativeAge: {
        type: OptionType.BOOLEAN,
        description: "Display the age of a message next to its author.",
        default: true,
        onChange: () => refreshMessageDecorations(),
    },
});

let timer: ReturnType<typeof setInterval> | undefined;

function relativeAge(ms: number): string {
    const sec = Math.max(0, Math.floor((Date.now() - ms) / 1000));
    if (sec < 60) return "just now";
    const min = Math.floor(sec / 60);
    if (min < 60) return `${min}m ago`;
    const hr = Math.floor(min / 60);
    if (hr < 24) return `${hr}h ago`;
    const day = Math.floor(hr / 24);
    if (day < 7) return `${day}d ago`;
    const wk = Math.floor(day / 7);
    if (wk < 5) return `${wk}w ago`;
    if (day < 365) return `${Math.min(11, Math.floor(day / 30))}mo ago`;
    return `${Math.floor(day / 365)}y ago`;
}

definePlugin({
    name: "MessageTimestamps",
    description: "Shows how long ago each message was sent next to its author.",
    authors: [{ name: "fagner" }, DeadboltDevs.Zot],
    tags: ["Chat", "Appearance"],
    settings,

    renderMessageDecoration({ message }) {
        if (!settings.store.showRelativeAge) return null;
        return { type: "text", text: relativeAge(timestampFromSnowflake(message.id)), size: 11, color: "muted" };
    },

    start() {
        timer = setInterval(() => refreshMessageDecorations(), 60_000);
    },

    stop() {
        clearInterval(timer);
    },
});
