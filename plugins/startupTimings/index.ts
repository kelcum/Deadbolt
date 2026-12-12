const { OptionType, definePlugin, definePluginSettings, native, ui } = equicord;

interface TimingLog {
    label: string;
    timestamp: number;
}

let startedAt = 0;
let readyAt = 0;
let identifiedAt = 0;
let supplementalAt = 0;
let firstGuildAt = 0;
let traceEndAt = 0;
let serverTrace = "";
let logs: TimingLog[] = [];

function record(label: string, ts = Date.now()) {
    logs.push({ label, timestamp: ts });
    if (logs.length > 50) logs = logs.slice(-50);
}

function extractTrace(data: any): string {
    if (!data || !Array.isArray(data._trace)) return "";
    try {
        return data._trace
            .map((entry: unknown) => (typeof entry === "string" ? entry : JSON.stringify(entry)))
            .join("\n");
    } catch {
        return "";
    }
}

function formatSummary(): string {
    const startTime = logs[0]?.timestamp ?? startedAt;
    let lastTs = startTime;
    const rows = logs.map(entry => {
        const sinceStart = ((entry.timestamp - startTime) / 1000).toFixed(3);
        const sinceLast = ((entry.timestamp - lastTs) / 1000).toFixed(3);
        lastTs = entry.timestamp;
        return `${sinceStart}s (+${sinceLast}s)  ${entry.label}`;
    });
    if (serverTrace) {
        rows.push("", "Server Trace:", serverTrace);
    }
    return rows.join("\n");
}

const settings = definePluginSettings({
    timings: {
        type: OptionType.COMPONENT,
        description: "Startup Timings",
        render(): Equicord.UiNode {
            const startTime = logs[0]?.timestamp ?? startedAt;
            let lastTs = startTime;
            const rows: Equicord.UiNode[] = logs.map(entry => {
                const sinceStart = ((entry.timestamp - startTime) / 1000).toFixed(3);
                const sinceLast = ((entry.timestamp - lastTs) / 1000).toFixed(3);
                lastTs = entry.timestamp;
                return {
                    type: "row",
                    gap: 10,
                    children: [
                        { type: "text", text: `${sinceStart}s`, size: 12, width: 64, color: "muted" },
                        { type: "text", text: `+${sinceLast}s`, size: 12, width: 64, color: "muted" },
                        { type: "text", text: entry.label, size: 12 },
                    ],
                };
            });

            const children: Equicord.UiNode[] = [
                {
                    type: "row",
                    gap: 8,
                    justify: "between",
                    children: [
                        {
                            type: "row",
                            gap: 6,
                            children: [
                                { type: "icon", icon: "icons/Clock.svg", size: 16, color: "brand" },
                                { type: "heading", title: "Startup Timings", description: "Gateway and plugin startup milestones." },
                            ],
                        },
                        {
                            type: "button",
                            id: "st-copy",
                            label: "Copy",
                            variant: "secondary",
                            size: "small",
                            action: "copy",
                        },
                    ],
                },
                ...(traceEndAt
                    ? [{ type: "text" as const, text: `Trace ended at: ${new Date(traceEndAt).toTimeString()}`, size: 11, color: "muted" as const }]
                    : []),
                {
                    type: "row",
                    gap: 10,
                    children: [
                        { type: "text", text: "Start", size: 11, weight: 600, width: 64, color: "muted" },
                        { type: "text", text: "Interval", size: 11, weight: 600, width: 64, color: "muted" },
                        { type: "text", text: "Event", size: 11, weight: 600, color: "muted" },
                    ],
                },
                ...(rows.length
                    ? rows
                    : [{ type: "text" as const, text: "No startup events recorded yet.", size: 12, color: "muted" as const }]),
            ];

            if (serverTrace) {
                children.push(
                    { type: "divider" },
                    { type: "heading", title: "Server Trace" },
                    { type: "text", text: serverTrace, size: 11, color: "muted" },
                );
            }

            return {
                type: "card",
                gap: 6,
                padding: 10,
                bordered: true,
                children,
            };
        },
        onAction(action: string) {
            if (action === "copy") {
                native.copyToClipboard?.(formatSummary());
                native.showToast?.("Copied startup timings to clipboard.", "success");
            }
        },
    },
});

definePlugin({
    name: "StartupTimings",
    description: "Adds Startup Timings to the Settings menu",
    tags: ["Developers"],
    authors: [{ name: "Megumin", id: "545581357812678656" }],
    settings,

    start() {
        startedAt = Date.now();
        logs = [];
        record("Plugin Start", startedAt);
    },

    stop() {
        startedAt = 0;
        readyAt = 0;
        identifiedAt = 0;
        supplementalAt = 0;
        firstGuildAt = 0;
        traceEndAt = 0;
        serverTrace = "";
        logs = [];
    },

    gatewaySend: {
        IDENTIFY() {
            if (!identifiedAt) {
                identifiedAt = Date.now();
                record("Gateway IDENTIFY", identifiedAt);
            }
        },
    },
    gateway: {
        READY(data) {
            if (!readyAt) {
                readyAt = Date.now();
                traceEndAt = readyAt;
                record("Gateway READY", readyAt);
            }
            const trace = extractTrace(data);
            if (trace) serverTrace = trace;
        },
        READY_SUPPLEMENTAL(data) {
            if (!supplementalAt) {
                supplementalAt = Date.now();
                traceEndAt = supplementalAt;
                record("Gateway READY_SUPPLEMENTAL", supplementalAt);
            }
            const trace = extractTrace(data);
            if (trace) serverTrace = serverTrace ? `${serverTrace}\n${trace}` : trace;
        },
        RESUMED() {
            record("Gateway RESUMED");
        },
        SESSIONS_REPLACE() {
            if (logs.every(l => l.label !== "First SESSIONS_REPLACE")) {
                record("First SESSIONS_REPLACE");
            }
        },
        GUILD_CREATE() {
            if (!firstGuildAt) {
                firstGuildAt = Date.now();
                record("First GUILD_CREATE", firstGuildAt);
            }
        },
    },

    commands: [
        {
            name: "timings",
            description: "Show Equicord startup and gateway READY timings",
            usage: "/timings",
            execute() {
                const delta = (at: number) => at && startedAt ? `${at - startedAt} ms` : "not observed";
                const lines = [
                    `Gateway IDENTIFY: ${delta(identifiedAt)}`,
                    `Gateway READY: ${delta(readyAt)}`,
                    `Gateway READY_SUPPLEMENTAL: ${delta(supplementalAt)}`,
                ];
                if (firstGuildAt) lines.push(`First GUILD_CREATE: ${delta(firstGuildAt)}`);
                if (serverTrace) lines.push("", "Server Trace:", serverTrace);
                lines.push("", "See Startup Timings in Equicord settings for full details.");
                ui.modals.alert("Gateway startup timings", lines.join("\n"));
                return { cancel: true };
            },
        },
    ],
});
