const { OptionType, definePlugin, definePluginSettings, dataStore, messages, native } = equicord;

const REASONS_KEY = "BetterBanReasons_reasons";

interface BanReason {
    text: string;
    deleteSeconds?: number;
}

const DELETE_DURATION_OPTIONS = [
    { label: "Discord default", value: "default" },
    { label: "Don't delete any", value: "0" },
    { label: "Previous hour", value: "3600" },
    { label: "Previous 6 hours", value: "21600" },
    { label: "Previous 12 hours", value: "43200" },
    { label: "Previous 24 hours", value: "86400" },
    { label: "Previous 3 days", value: "259200" },
    { label: "Previous 7 days", value: "604800" },
] as const;

let customReasons: BanReason[] = [];
let active = false;
let currentRunId = 0;

function normalizeReason(entry: unknown): BanReason | null {
    if (typeof entry === "string") {
        return { text: entry };
    }
    if (entry && typeof entry === "object") {
        const obj = entry as Record<string, unknown>;
        const text = typeof obj.text === "string" ? obj.text : "";
        const deleteSeconds = typeof obj.deleteSeconds === "number" && Number.isFinite(obj.deleteSeconds)
            ? obj.deleteSeconds
            : undefined;
        return deleteSeconds === undefined ? { text } : { text, deleteSeconds };
    }
    return null;
}

function saveReasons(next: BanReason[]): void {
    customReasons = next;
    void dataStore.set(REASONS_KEY, customReasons);
}

function formatDuration(deleteSeconds?: number): string {
    if (deleteSeconds === undefined) return "Discord default";
    const match = DELETE_DURATION_OPTIONS.find(o => o.value === String(deleteSeconds));
    return match ? match.label : `${deleteSeconds}s`;
}

const settings = definePluginSettings({
    reasons: {
        description: "Your custom reasons",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "heading", title: "Reasons" },
                    ...customReasons.map((r, i): Equicord.UiNode => ({
                        type: "card",
                        gap: 6,
                        padding: 8,
                        bordered: true,
                        children: [
                            {
                                type: "row",
                                gap: 8,
                                justify: "between",
                                children: [
                                    {
                                        type: "input",
                                        id: `bbr-reason-${i}`,
                                        value: r.text,
                                        placeholder: "Reason",
                                        action: `set-text:${i}`,
                                    },
                                    {
                                        type: "button",
                                        id: `bbr-remove-${i}`,
                                        label: "Remove",
                                        tooltip: "Remove reason",
                                        icon: "icons/Trash.svg",
                                        variant: "danger_secondary",
                                        color: "danger",
                                        size: "small",
                                        action: `remove:${i}`,
                                    },
                                ],
                            },
                            {
                                type: "row",
                                gap: 8,
                                justify: "between",
                                children: [
                                    { type: "text", text: "Message Auto-delete duration", color: "muted" },
                                    {
                                        type: "select",
                                        id: `bbr-duration-${i}`,
                                        value: r.deleteSeconds === undefined ? "default" : String(r.deleteSeconds),
                                        grow: true,
                                        options: DELETE_DURATION_OPTIONS,
                                        action: `set-duration:${i}`,
                                    },
                                ],
                            },
                        ],
                    })),
                    {
                        type: "button",
                        id: "bbr-add-reason",
                        label: "Add another reason",
                        tooltip: "Add a custom ban reason preset",
                        icon: "icons/PlusSmall.svg",
                        variant: "secondary",
                        size: "medium",
                        action: "add",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "add") {
                saveReasons([...customReasons, { text: "" }]);
                return;
            }
            if (action.startsWith("remove:")) {
                const idx = Number(action.slice(7));
                if (Number.isInteger(idx) && idx >= 0 && idx < customReasons.length) {
                    saveReasons(customReasons.filter((_, j) => j !== idx));
                }
                return;
            }
            if (action.startsWith("set-text:")) {
                const idx = Number(action.slice(9));
                if (Number.isInteger(idx) && idx >= 0 && idx < customReasons.length && typeof value === "string") {
                    saveReasons(customReasons.map((x, j) => (j === idx ? { ...x, text: value } : x)));
                }
                return;
            }
            if (action.startsWith("set-duration:")) {
                const idx = Number(action.slice(13));
                if (Number.isInteger(idx) && idx >= 0 && idx < customReasons.length && typeof value === "string") {
                    const deleteSeconds = value === "default" ? undefined : Number(value);
                    saveReasons(customReasons.map((x, j) => (
                        j === idx
                            ? (deleteSeconds === undefined || Number.isNaN(deleteSeconds) ? { text: x.text } : { ...x, deleteSeconds })
                            : x
                    )));
                }
            }
        },
    },
    isTextInputDefault: {
        type: OptionType.BOOLEAN,
        description: 'Shows a text input instead of a select menu by default. (Equivalent to clicking the "Other" option)',
        default: false,
    },
});

const BAN_ENDPOINT_RE = /\/guilds\/\d+\/bans\/\d+(?:\?|$)/;

definePlugin({
    name: "BetterBanReasons",
    description: "Create custom reasons to use in the Discord ban modal, and/or show a text input by default instead of the options.",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Inbestigator", id: "761777382041714690" },
        { name: "yonn2222", id: "821835831844012103" },
    ],
    settings,

    async start() {
        active = true;
        const runId = ++currentRunId;
        const saved = await dataStore.get<unknown[]>(REASONS_KEY);
        if (!active || runId !== currentRunId) return;
        if (Array.isArray(saved)) {
            customReasons = saved
                .map(normalizeReason)
                .filter((x): x is BanReason => x !== null);
        }
    },

    stop() {
        active = false;
        currentRunId++;
        customReasons = [];
    },

    onBeforeRestRequest(request) {
        if (request.method !== "PUT" || !BAN_ENDPOINT_RE.test(request.url)) return;
        if (!request.body || typeof request.body !== "object") return;
        const reasonText = typeof request.body.reason === "string" ? request.body.reason.trim() : "";
        if (!reasonText) return;
        const matched = customReasons.find(r => r.text.trim() === reasonText);
        if (
            matched?.deleteSeconds !== undefined
            && (request.body.delete_message_seconds == null || request.body.delete_message_seconds === 0)
        ) {
            request.body.delete_message_seconds = matched.deleteSeconds;
        }
    },

    commands: [
        {
            name: "banreason",
            description: "Manage or copy custom ban reason presets",
            usage: "/banreason [add|remove|duration|list|copy] [text|index]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const rest = ctx.args.slice(1).join(" ").trim();
                const nonEmpty = customReasons.filter(r => r.text.trim().length > 0);
                if (sub === "add" && rest) {
                    saveReasons([...customReasons, { text: rest }]);
                    messages.sendBotMessage(ctx.channelId, `Added ban reason #${nonEmpty.length + 1}: ${rest}`);
                } else if (sub === "remove") {
                    const idx = Number(rest) - 1;
                    const target = Number.isInteger(idx) && idx >= 0 ? nonEmpty[idx] : undefined;
                    if (target) {
                        const rawIdx = customReasons.indexOf(target);
                        if (rawIdx !== -1) {
                            customReasons.splice(rawIdx, 1);
                            saveReasons([...customReasons]);
                        }
                        messages.sendBotMessage(ctx.channelId, `Removed ban reason: ${target.text}`);
                    } else {
                        messages.sendBotMessage(ctx.channelId, "Ban reason index not found.");
                    }
                } else if (sub === "duration") {
                    const idx = Number(ctx.args[1]) - 1;
                    const durRaw = (ctx.args[2] || "").toLowerCase();
                    const target = Number.isInteger(idx) && idx >= 0 ? nonEmpty[idx] : undefined;
                    const validOpt = DELETE_DURATION_OPTIONS.find(o => o.value === durRaw);
                    if (!target || !validOpt) {
                        messages.sendBotMessage(
                            ctx.channelId,
                            "Usage: /banreason duration <index> <default|0|3600|21600|43200|86400|259200|604800>",
                        );
                    } else {
                        const nextSeconds = durRaw === "default" ? undefined : Number(durRaw);
                        saveReasons(customReasons.map(r => (
                            r === target
                                ? (nextSeconds === undefined ? { text: r.text } : { ...r, deleteSeconds: nextSeconds })
                                : r
                        )));
                        messages.sendBotMessage(
                            ctx.channelId,
                            `Updated auto-delete duration for "${target.text}" to ${validOpt.label}.`,
                        );
                    }
                } else if (sub === "copy") {
                    const idx = Math.max(0, Number(rest || 1) - 1);
                    const picked = nonEmpty[idx];
                    if (picked) {
                        native.copyToClipboard?.(picked.text);
                        messages.sendBotMessage(ctx.channelId, `Copied ban reason: ${picked.text}`);
                    } else {
                        messages.sendBotMessage(ctx.channelId, "Ban reason index not found.");
                    }
                } else {
                    const lines = nonEmpty.map((r, i) => `${i + 1}. ${r.text} (Auto-delete: ${formatDuration(r.deleteSeconds)})`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? lines.join("\n") : "No custom ban reasons saved.");
                }
                return { cancel: true };
            },
        },
    ],
});
