import { timestampFromSnowflake } from "../shared/snowflake";

const { definePlugin, ui, stores, messages, native } = equicord;

const cleanups: (() => void)[] = [];

function snowflakeToDate(id: string): Date | null {
    if (!/^\d{17,20}$/.test(id)) return null;
    try {
        const ms = timestampFromSnowflake(id);
        return Number.isFinite(ms) && ms > 0 ? new Date(ms) : null;
    } catch {
        return null;
    }
}

function formatFlooredRelative(targetMs: number, nowMs = Date.now()): { headline: string; breakdown: string } {
    const diffMs = nowMs - targetMs;
    const future = diffMs < 0;
    const absSec = Math.floor(Math.abs(diffMs) / 1000);

    const SEC_MIN = 60;
    const SEC_HOUR = 3600;
    const SEC_DAY = 86_400;
    const SEC_MONTH = 2_592_000; // 30 days
    const SEC_YEAR = 31_536_000; // 365 days

    let primary: string;
    if (absSec < SEC_MIN) {
        primary = absSec === 1 ? "1 second" : `${absSec} seconds`;
    } else if (absSec < SEC_HOUR) {
        const m = Math.floor(absSec / SEC_MIN);
        primary = m === 1 ? "1 minute" : `${m} minutes`;
    } else if (absSec < SEC_DAY) {
        const h = Math.floor(absSec / SEC_HOUR);
        primary = h === 1 ? "1 hour" : `${h} hours`;
    } else if (absSec < SEC_MONTH) {
        const d = Math.floor(absSec / SEC_DAY);
        primary = d === 1 ? "1 day" : `${d} days`;
    } else if (absSec < SEC_YEAR) {
        const mo = Math.floor(absSec / SEC_MONTH);
        primary = mo === 1 ? "1 month" : `${mo} months`;
    } else {
        const y = Math.floor(absSec / SEC_YEAR);
        primary = y === 1 ? "1 year" : `${y} years`;
    }

    let rem = absSec;
    const years = Math.floor(rem / SEC_YEAR); rem %= SEC_YEAR;
    const months = Math.floor(rem / SEC_MONTH); rem %= SEC_MONTH;
    const days = Math.floor(rem / SEC_DAY); rem %= SEC_DAY;
    const hours = Math.floor(rem / SEC_HOUR); rem %= SEC_HOUR;
    const mins = Math.floor(rem / SEC_MIN); rem %= SEC_MIN;

    const parts: string[] = [];
    if (years) parts.push(`${years}y`);
    if (months) parts.push(`${months}mo`);
    if (days) parts.push(`${days}d`);
    if (!years && hours) parts.push(`${hours}h`);
    if (!years && !months && mins) parts.push(`${mins}m`);
    if (parts.length === 0) parts.push(`${rem}s`);

    return {
        headline: future ? `in ${primary}` : `${primary} ago`,
        breakdown: parts.join(" "),
    };
}

function parseTimestampInput(raw: string): Date | null {
    const trimmed = raw.trim();
    const tagMatch = /^<t:(\d+)(?::[a-zA-Z])?>$/.exec(trimmed);
    if (tagMatch) return new Date(Number(tagMatch[1]) * 1000);
    if (/^\d{17,20}$/.test(trimmed)) return snowflakeToDate(trimmed);
    if (/^\d{13}$/.test(trimmed)) return new Date(Number(trimmed));
    if (/^\d{1,12}$/.test(trimmed)) return new Date(Number(trimmed) * 1000);
    const parsed = Date.parse(trimmed);
    return Number.isFinite(parsed) ? new Date(parsed) : null;
}

definePlugin({
    name: "DontRoundMyTimestamps",
    description: "Always rounds relative timestamps down, so 7.6y becomes 7y instead of 8y",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "Lexi", id: "506101469787717658" }],

    start() {
        while (cleanups.length) cleanups.pop()?.();
        cleanups.push(
            ui.contextMenus.add("message", {
                id: "dont-round-message-timestamp",
                label: "Exact Relative Timestamp",
                icon: "icons/Clock.svg",
                onClick(event) {
                    const msg = event.channelId && event.messageId
                        ? stores.message(event.channelId, event.messageId)
                        : undefined;
                    let date: Date | null = null;
                    if (typeof msg?.timestamp === "string") {
                        const ms = Date.parse(msg.timestamp);
                        if (Number.isFinite(ms)) date = new Date(ms);
                    }
                    if (!date && event.messageId) date = snowflakeToDate(event.messageId);
                    if (!date) {
                        native.showToast?.("Could not determine message timestamp.", "warning");
                        return;
                    }
                    const { headline, breakdown } = formatFlooredRelative(date.getTime());
                    const summary = `${headline} (${breakdown}) — ${date.toISOString()}`;
                    native.copyToClipboard?.(summary);
                    native.showToast?.(summary, "info");
                },
            }),
            ui.contextMenus.add("user-context", {
                id: "dont-round-user-age",
                label: "Account Age (Floored)",
                icon: "icons/Clock.svg",
                onClick(event) {
                    if (!event.userId) return;
                    const created = snowflakeToDate(event.userId);
                    if (!created) {
                        native.showToast?.("Could not decode user creation date.", "warning");
                        return;
                    }
                    const user = stores.user(event.userId);
                    const name = user?.global_name || user?.username || event.userId;
                    const { headline, breakdown } = formatFlooredRelative(created.getTime());
                    const summary = `${name}: created ${headline} (${breakdown})`;
                    native.copyToClipboard?.(summary);
                    native.showToast?.(summary, "info");
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "reltime",
            description: "Format a unix timestamp, <t:...> tag, ISO date, or Discord snowflake with floored relative time",
            usage: "/reltime <unixSeconds|snowflake|isoDate>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /reltime <unixSeconds|snowflake|isoDate>");
                    return { cancel: true };
                }
                const date = parseTimestampInput(raw);
                if (!date) {
                    messages.sendBotMessage(ctx.channelId, `Could not parse timestamp: "${raw}".`);
                    return { cancel: true };
                }
                const { headline, breakdown } = formatFlooredRelative(date.getTime());
                messages.sendBotMessage(ctx.channelId, `${headline} (${breakdown}) — ${date.toISOString()}`);
                return { cancel: true };
            },
        },
    ],
});
