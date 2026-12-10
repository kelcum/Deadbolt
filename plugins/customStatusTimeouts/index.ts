const { OptionType, definePlugin, definePluginSettings, RestAPI, native, messages } = equicord;

const Millis = {
    SECOND: 1_000,
    MINUTE: 60_000,
    HOUR: 3_600_000,
    DAY: 86_400_000,
    WEEK: 604_800_000,
    DAYS_30: 2_592_000_000,
} as const;

interface TimeoutPreset {
    duration?: number;
    label: string;
    spec: string;
}

const settings = definePluginSettings({
    showForeverOnTop: {
        type: OptionType.BOOLEAN,
        description: "Show the Forever option at the top of the list instead of the bottom.",
        restartNeeded: true,
        default: true,
    },
    extraSeconds: {
        type: OptionType.STRING,
        description: "Extra seconds to add, separated by a comma (e.g. 5, 10, 30)",
        restartNeeded: true,
        default: "15, 30, 45",
    },
    extraMinutes: {
        type: OptionType.STRING,
        description: "Extra minutes to add, separated by a comma (e.g. 5, 10, 30)",
        restartNeeded: true,
        default: "5, 10, 30",
    },
    extraHours: {
        type: OptionType.STRING,
        description: "Extra hours to add, separated by a comma (e.g. 2, 4, 6, 12)",
        restartNeeded: true,
        default: "2, 4, 6, 12",
    },
    extraDays: {
        type: OptionType.STRING,
        description: "Extra days to add, separated by a comma (e.g. 1, 2)",
        restartNeeded: true,
        default: "1, 2",
    },
});

function parseNumberList(str: string): number[] {
    return str
        .split(",")
        .map(s => Number(s.trim()))
        .filter(n => Number.isFinite(n) && n > 0);
}

function buildTimeouts(): TimeoutPreset[] {
    const existing: TimeoutPreset[] = [
        { duration: 15 * Millis.MINUTE, label: "For 15 Minutes", spec: "15m" },
        { duration: 1 * Millis.HOUR, label: "For 1 Hour", spec: "1h" },
        { duration: 8 * Millis.HOUR, label: "For 8 Hours", spec: "8h" },
        { duration: 24 * Millis.HOUR, label: "For 24 Hours", spec: "24h" },
        { duration: undefined, label: "Forever", spec: "forever" },
    ];

    const seconds = parseNumberList(settings.store.extraSeconds);
    const minutes = parseNumberList(settings.store.extraMinutes);
    const hours = parseNumberList(settings.store.extraHours);
    const days = parseNumberList(settings.store.extraDays);
    const weeks = [1, 2, 3];
    const months = [2, 4];

    const extra: TimeoutPreset[] = [
        ...seconds.map(s => ({ duration: s * Millis.SECOND, label: `For ${s} ${s === 1 ? "Second" : "Seconds"}`, spec: `${s}s` })),
        ...minutes.map(m => ({ duration: m * Millis.MINUTE, label: `For ${m} ${m === 1 ? "Minute" : "Minutes"}`, spec: `${m}m` })),
        ...hours.map(h => ({ duration: h * Millis.HOUR, label: `For ${h} ${h === 1 ? "Hour" : "Hours"}`, spec: `${h}h` })),
        ...days.map(d => ({ duration: d * Millis.DAY, label: `For ${d} ${d === 1 ? "Day" : "Days"}`, spec: `${d}d` })),
        ...weeks.map(w => ({ duration: w * Millis.WEEK, label: `For ${w} ${w === 1 ? "Week" : "Weeks"}`, spec: `${w}w` })),
        ...months.map(m => ({ duration: m * Millis.DAYS_30, label: `For ${m} ${m === 1 ? "Month" : "Months"}`, spec: `${m}mo` })),
    ];

    const deduped = new Map<string, TimeoutPreset>();
    for (const item of [...existing, ...extra]) {
        const key = item.duration === undefined ? "forever" : String(item.duration);
        if (!deduped.has(key)) deduped.set(key, item);
    }

    return [...deduped.values()].sort((a, b) => {
        if (a.duration === undefined) return settings.store.showForeverOnTop ? -1 : 1;
        if (b.duration === undefined) return settings.store.showForeverOnTop ? 1 : -1;
        return a.duration - b.duration;
    });
}

function parseDurationMs(spec: string): number | null {
    if (spec.toLowerCase() === "forever") return 0;
    const m = spec.match(/^(\d+)(s|m|h|d|w|mo)$/i);
    if (!m) return null;
    const n = Number(m[1]);
    if (!Number.isFinite(n) || n <= 0) return null;
    switch (m[2].toLowerCase()) {
        case "s": return n * Millis.SECOND;
        case "m": return n * Millis.MINUTE;
        case "h": return n * Millis.HOUR;
        case "d": return n * Millis.DAY;
        case "w": return n * Millis.WEEK;
        case "mo": return n * Millis.DAYS_30;
        default: return null;
    }
}

definePlugin({
    name: "CustomStatusTimeouts",
    description: "Adds configurable timeout presets to the status (presence) menu.",
    tags: ["Activity", "Utility"],
    authors: [
        { name: "Kiri", id: "310525496771346434" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    commands: [
        {
            name: "customstatus",
            description: "Set a custom status with a timeout preset, list presets, or clear it",
            usage: "/customstatus <duration|forever|presets|clear> [text]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw || raw.toLowerCase() === "presets") {
                    const presets = buildTimeouts();
                    messages.sendBotMessage(
                        ctx.channelId,
                        `CustomStatusTimeouts presets:\n${presets.map(p => `• ${p.label} (${p.spec})`).join("\n")}`,
                    );
                    return { cancel: true };
                }

                if (raw.toLowerCase() === "clear") {
                    RestAPI.patch({
                        url: "/users/@me/settings",
                        body: { custom_status: null },
                    })
                        .then(() => native.showToast?.("Custom status cleared"))
                        .catch(() => native.showToast?.("Failed to clear custom status.", "danger"));
                    return { cancel: true };
                }

                const m = raw.match(/^(\S+)\s+([\s\S]+)$/);
                if (!m) {
                    native.showToast?.("Usage: /customstatus <duration|forever> <text> (e.g. 30m Taking a break)");
                    return { cancel: true };
                }

                const ms = parseDurationMs(m[1]);
                if (ms === null) {
                    native.showToast?.("CustomStatusTimeouts: use e.g. /customstatus 30m Taking a break (s/m/h/d/w/mo/forever)");
                    return { cancel: true };
                }

                const text = m[2].trim();
                const expiresAt = ms === 0 ? null : new Date(Date.now() + ms).toISOString();
                RestAPI.patch({
                    url: "/users/@me/settings",
                    body: { custom_status: { text, expires_at: expiresAt } },
                })
                    .then(() => native.showToast?.(`Custom status set (${m[1]}): ${text}`))
                    .catch(() => native.showToast?.("Failed to update custom status.", "danger"));
                return { cancel: true };
            },
        },
    ],
});
