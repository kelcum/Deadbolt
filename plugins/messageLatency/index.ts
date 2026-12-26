import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { timestampFromSnowflake } from "../shared/snowflake";

const DISCORD_KT_DELAY = 1471228928;
const TROLL_LIMIT = 2 * 60 * 1000;

function snowflakeToMs(id: unknown): number | null {
    if (typeof id !== "string" || !/^\d{17,20}$/.test(id)) return null;
    try {
        return timestampFromSnowflake(id);
    } catch {
        return null;
    }
}

function stringDelta(delta: number, showMillis: boolean): string {
    const diff = {
        days: Math.floor(delta / (60 * 60 * 24 * 1000)),
        hours: Math.floor((delta / (60 * 60 * 1000)) % 24),
        minutes: Math.floor((delta / (60 * 1000)) % 60),
        seconds: Math.floor((delta / 1000) % 60),
        milliseconds: Math.floor(delta % 1000),
    };
    type DiffKey = keyof typeof diff;
    const keys: DiffKey[] = ["days", "hours", "minutes", "seconds", "milliseconds"];
    const str = (k: DiffKey) => diff[k] > 0 ? `${diff[k]} ${diff[k] > 1 ? k : k.slice(0, -1)}` : null;

    const ts = keys.reduce((prev, k) => {
        const s = str(k);
        if (!s) return prev;
        if (!prev) return s;
        const sep = (showMillis ? k === "milliseconds" : k === "seconds") ? " and " : " ";
        return prev + sep + s;
    }, "");

    return ts || "0 seconds";
}

const settings = definePluginSettings({
    latency: {
        type: OptionType.NUMBER,
        description: "Threshold in seconds for latency indicator",
        default: 2,
        min: 0,
        onChange: () => refreshMessageDecorations(),
    },
    detectDiscordKotlin: {
        type: OptionType.BOOLEAN,
        description: "Detect old Discord Android clients",
        default: true,
        onChange: () => refreshMessageDecorations(),
    },
    showMillis: {
        type: OptionType.BOOLEAN,
        description: "Show milliseconds",
        default: false,
        onChange: () => refreshMessageDecorations(),
    },
    ignoreSelf: {
        type: OptionType.BOOLEAN,
        description: "Don't add indicator to your own messages",
        default: false,
        onChange: () => refreshMessageDecorations(),
    },
});

definePlugin({
    name: "MessageLatency",
    description: "Displays an indicator for messages that took ≥n seconds to send",
    authors: [Devs.arHSM],
    isVencord: true,
    tags: ["Chat", "Utility"],
    settings,

    renderMessageDecoration({ message: msg }) {
        if (!msg || msg.nonce == null) return null;
        if (msg.author?.bot) return null;

        const meId = settings.store.ignoreSelf ? UserStore.getCurrentUser()?.id : null;
        if (meId && msg.author?.id === meId) return null;

        const idMs = snowflakeToMs(msg.id);
        const nonceMs = snowflakeToMs(String(msg.nonce));
        if (idMs === null || nonceMs === null) return null;

        const { detectDiscordKotlin, showMillis } = settings.store;
        const latencySecs = typeof settings.store.latency === "number" && Number.isFinite(settings.store.latency)
            ? Math.max(0, settings.store.latency)
            : 2;

        let isDiscordKotlin = false;
        let delta = idMs - nonceMs;
        if (!showMillis) {
            delta = Math.round(delta / 1000) * 1000;
        }

        if (-delta >= DISCORD_KT_DELAY - 86400000) {
            isDiscordKotlin = Boolean(detectDiscordKotlin);
            delta += DISCORD_KT_DELAY;
        }

        const abs = Math.abs(delta);
        const ahead = abs !== delta;
        const latencyMillis = latencySecs * 1000;

        if (abs < latencyMillis && !isDiscordKotlin) return null;

        const formatted = abs >= latencyMillis ? stringDelta(abs, Boolean(showMillis)) : null;
        const summary = !formatted
            ? "User is suspected to be on an old Discord Android client"
            : (ahead
                ? `This user's clock is ${formatted} ahead.`
                : `This message was sent with a delay of ${formatted}.`)
            + (isDiscordKotlin ? " User is suspected to be on an old Discord Android client." : "");

        const severity = isDiscordKotlin
            ? "success"
            : delta >= TROLL_LIMIT || ahead
                ? "info"
                : delta >= latencyMillis * 2
                    ? "danger"
                    : "warning";

        return {
            type: "icon",
            icon: severity === "danger"
                ? "icons/ConnectionBad.svg"
                : severity === "info" ? "icons/ConnectionFine.svg" : "icons/ConnectionAverage.svg",
            size: 16,
            color: severity === "danger" ? "danger" : severity === "success" ? "positive" : severity === "info" ? "muted" : undefined,
            tooltip: summary,
        };
    },
});
