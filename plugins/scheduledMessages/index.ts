import { DISCORD_EPOCH } from "../shared/snowflake";

const { OptionType, definePlugin, definePluginSettings, storage, stores, ui, messages, RestAPI, native } = equicord;

interface ScheduledItem {
    id: string;
    channelId: string;
    content: string;
    sendAt: number;
    createdAt?: number;
}

const STORAGE_KEY = "scheduledQueue";

let running = false;
let timerId: number | null = null;
let isProcessing = false;
let scheduleMode = false;
let removeAccessory: (() => void) | null = null;
let activeAccessoryMsgId: string | null = null;
const sentTimestamps = new Map<string, number[]>();
const inFlightIds = new Set<string>();
const cleanups: (() => void)[] = [];

function createNonce(): string {
    const ms = BigInt(Date.now()) - DISCORD_EPOCH;
    return String((ms > 0n ? ms : 0n) << 22n);
}

function loadQueue(): ScheduledItem[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    if (!Array.isArray(raw)) return [];
    return raw.filter(
        (x): x is ScheduledItem =>
            Boolean(x && typeof x.id === "string" && typeof x.channelId === "string" && typeof x.content === "string" && typeof x.sendAt === "number"),
    );
}

function saveQueue(items: ScheduledItem[]): void {
    items.sort((a, b) => a.sendAt - b.sendAt);
    storage.set(STORAGE_KEY, items as unknown as Equicord.Json);
}

function safeFormatDateTime(ms: number): string {
    const d = new Date(ms);
    if (Number.isNaN(d.getTime())) return String(ms);
    try {
        return d.toLocaleString();
    } catch {
        return d.toISOString();
    }
}

function safeFormatTime(ms: number): string {
    const d = new Date(ms);
    if (Number.isNaN(d.getTime())) return String(ms);
    try {
        return d.toLocaleTimeString();
    } catch {
        return d.toISOString().slice(11, 19);
    }
}

function formatRemaining(sendAt: number): string {
    const timeLeft = sendAt - Date.now();
    if (timeLeft <= 0) return "";
    const mins = Math.floor(timeLeft / 60_000);
    const hrs = Math.floor(mins / 60);
    const days = Math.floor(hrs / 24);
    if (days > 0) return ` (${days}d ${hrs % 24}h remaining)`;
    if (hrs > 0) return ` (${hrs}h ${mins % 60}m remaining)`;
    return ` (${mins}m remaining)`;
}

function getChannelLabel(channelId: string): string {
    const ch = stores.channel(channelId);
    if (!ch) return `#${channelId}`;
    if (ch.type === 1) {
        const recip = Array.isArray(ch.recipients) ? ch.recipients[0] : undefined;
        const user = typeof recip === "string" ? stores.user(recip) : recip;
        return String(user?.global_name || user?.username || "DM");
    }
    if (ch.type === 3) {
        return String(ch.name || "Group DM");
    }
    if (ch.name) return `#${ch.name}`;
    return `#${channelId}`;
}

function clearPhantomAccessory(): void {
    removeAccessory?.();
    removeAccessory = null;
    activeAccessoryMsgId = null;
}

function syncPhantomAccessory(): void {
    if (!running) {
        clearPhantomAccessory();
        return;
    }
    const queue = loadQueue();
    const next = queue[0];
    const nextLabel = next
        ? `Scheduled (${queue.length}) · Next: ${safeFormatTime(next.sendAt)}${formatRemaining(next.sendAt)}`
        : "";
    ui.headerBar.update("scheduled-messages-view", {
        label: queue.length ? `Scheduled (${queue.length})` : "View Scheduled Messages",
        tooltip: nextLabel || "View Scheduled Messages",
        active: queue.length > 0,
        color: queue.length > 0 ? "brand" : "default",
    });
    if (!settings.store.showPhantomMessages || !next) {
        clearPhantomAccessory();
        return;
    }
    const recent = stores.messages(next.channelId, 1);
    const latestMsg = recent[recent.length - 1];
    const latestId = typeof latestMsg?.id === "string" ? latestMsg.id : "";
    if (!latestId) {
        clearPhantomAccessory();
        return;
    }
    if (removeAccessory && activeAccessoryMsgId === latestId) {
        ui.messageAccessories.update(
            `scheduled-messages-phantom-${latestId}`,
            {
                icon: "icons/PaperClock.svg",
                label: nextLabel,
                tooltip: "Click to view scheduled messages",
                messageId: latestId,
            },
            latestId,
        );
        return;
    }
    clearPhantomAccessory();
    activeAccessoryMsgId = latestId;
    removeAccessory = ui.messageAccessories.add(
        `scheduled-messages-phantom-${latestId}`,
        {
            icon: "icons/PaperClock.svg",
            label: nextLabel,
            tooltip: "Click to view scheduled messages",
            messageId: latestId,
            onClick: openViewScheduledModal,
        },
        latestId,
    );
}

function parseScheduleTime(spec: string): number | null {
    const trimmed = spec.trim();
    // Compound or single relative delay: 30s, 10m, 1h30m, 2d
    const compoundRe = /^(?:(\d+(?:\.\d+)?)d)?(?:(\d+(?:\.\d+)?)h)?(?:(\d+(?:\.\d+)?)m)?(?:(\d+(?:\.\d+)?)s)?$/i;
    const rel = trimmed.match(compoundRe);
    if (rel && (rel[1] || rel[2] || rel[3] || rel[4])) {
        const ms = (Number(rel[1] || 0) * 86_400_000)
            + (Number(rel[2] || 0) * 3_600_000)
            + (Number(rel[3] || 0) * 60_000)
            + (Number(rel[4] || 0) * 1_000);
        if (Number.isFinite(ms) && ms > 0) return Date.now() + Math.round(ms);
    }

    // Time of day HH:MM (today, or tomorrow if already passed)
    const hhmm = trimmed.match(/^(\d{1,2}):(\d{2})$/);
    if (hhmm) {
        const h = Number(hhmm[1]);
        const m = Number(hhmm[2]);
        if (h >= 0 && h <= 23 && m >= 0 && m <= 59) {
            const target = new Date();
            target.setHours(h, m, 0, 0);
            if (target.getTime() <= Date.now()) target.setDate(target.getDate() + 1);
            return target.getTime();
        }
    }

    // ISO timestamp
    const parsed = Date.parse(trimmed);
    if (Number.isFinite(parsed) && parsed > Date.now()) return parsed;

    return null;
}

function scheduleMessage(channelId: string, content: string, sendAt: number): { ok: boolean; error?: string; item?: ScheduledItem; } {
    const maxPerMin = Math.max(1, Number(settings.store.maxMessagesPerMinute) || 3);
    const minuteStart = Math.floor(sendAt / 60_000) * 60_000;
    const queue = loadQueue();
    const bucketCount = queue.filter(
        m => m.channelId === channelId && m.sendAt >= minuteStart && m.sendAt < minuteStart + 60_000,
    ).length;
    if (bucketCount >= maxPerMin) {
        return { ok: false, error: `Maximum of ${maxPerMin} messages per channel per minute reached.` };
    }

    const item: ScheduledItem = {
        id: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
        channelId,
        content: content.trim(),
        sendAt,
        createdAt: Date.now(),
    };
    queue.push(item);
    saveQueue(queue);
    syncPhantomAccessory();
    return { ok: true, item };
}

function rescheduleMessage(id: string, sendAt: number): { ok: boolean; error?: string; item?: ScheduledItem; } {
    const queue = loadQueue();
    const target = queue.find(m => m.id === id);
    if (!target) return { ok: false, error: `Scheduled message "${id}" not found.` };
    if (sendAt <= Date.now()) return { ok: false, error: "Please select a future date and time." };

    const maxPerMin = Math.max(1, Number(settings.store.maxMessagesPerMinute) || 3);
    const minuteStart = Math.floor(sendAt / 60_000) * 60_000;
    const bucketCount = queue.filter(
        m => m.id !== id && m.channelId === target.channelId && m.sendAt >= minuteStart && m.sendAt < minuteStart + 60_000,
    ).length;
    if (bucketCount >= maxPerMin) {
        return { ok: false, error: `Maximum of ${maxPerMin} messages per channel per minute reached.` };
    }
    target.sendAt = sendAt;
    saveQueue(queue);
    syncPhantomAccessory();
    return { ok: true, item: target };
}

async function sendItem(item: ScheduledItem): Promise<boolean> {
    try {
        await RestAPI.post({
            url: `/channels/${item.channelId}/messages`,
            body: { content: item.content, nonce: createNonce() },
        });
        if (settings.store.showNotifications) {
            native.showToast?.(
                `Scheduled message sent to ${getChannelLabel(item.channelId)}: ${item.content.slice(0, 60)}`,
                "success",
            );
        }
        return true;
    } catch {
        if (settings.store.showNotifications) {
            native.showToast?.(`Failed to send scheduled message to ${getChannelLabel(item.channelId)}`, "danger");
        }
        return false;
    }
}

async function checkDueMessages(): Promise<void> {
    if (!running || isProcessing) return;
    isProcessing = true;
    try {
        const now = Date.now();
        const queue = loadQueue();
        if (queue.length === 0) {
            syncPhantomAccessory();
            return;
        }

        const maxPerMin = Math.max(1, Number(settings.store.maxMessagesPerMinute) || 3);
        const plannedPerChannel = new Map<string, number>();
        const due: ScheduledItem[] = [];

        for (const item of queue) {
            if (item.sendAt > now || inFlightIds.has(item.id)) continue;
            const recentCount = (sentTimestamps.get(item.channelId) ?? []).filter(t => now - t < 60_000).length;
            const planned = plannedPerChannel.get(item.channelId) ?? 0;
            if (recentCount + planned >= maxPerMin) continue;
            plannedPerChannel.set(item.channelId, planned + 1);
            due.push(item);
        }

        for (const item of due) {
            if (!running) break;
            if (inFlightIds.has(item.id)) continue;
            inFlightIds.add(item.id);
            let sent = false;
            try {
                sent = await sendItem(item);
            } finally {
                inFlightIds.delete(item.id);
            }
            if (sent) {
                const sentAt = Date.now();
                const recent = (sentTimestamps.get(item.channelId) ?? []).filter(t => sentAt - t < 60_000);
                recent.push(sentAt);
                sentTimestamps.set(item.channelId, recent);
                saveQueue(loadQueue().filter(m => m.id !== item.id));
            }
        }
        if (running) syncPhantomAccessory();
    } finally {
        isProcessing = false;
    }
}

function restartScheduler(): void {
    if (timerId !== null) {
        clearInterval(timerId);
        timerId = null;
    }
    if (!running) return;
    const sec = Math.max(5, Number(settings.store.checkIntervalSeconds) || 10);
    timerId = setInterval(() => { void checkDueMessages(); }, sec * 1000);
}

function openViewScheduledModal(): void {
    const queue = loadQueue();
    if (!queue.length) {
        ui.modals.alert(
            "Scheduled Messages",
            "No scheduled messages pending.\n\nSchedule one with /schedule <delay|HH:MM> <message> or toggle the Calendar button in the chat bar.",
        );
        return;
    }
    const lines = queue.map(item =>
        `• [${item.id}] ${getChannelLabel(item.channelId)} @ ${safeFormatDateTime(item.sendAt)}${formatRemaining(item.sendAt)}\n  ${item.content.slice(0, 120)}`,
    );
    ui.modals.confirm({
        title: `Scheduled Messages (${queue.length})`,
        body: [
            lines.join("\n\n"),
            "Commands: /schedule sendnow <id> · /schedule reschedule <id> <time> · /schedule cancel <id> · /schedule clear",
        ].join("\n\n"),
        confirmText: "Clear All",
        onConfirm() {
            saveQueue([]);
            syncPhantomAccessory();
            native.showToast?.("Cleared all scheduled messages.", "info");
        },
    });
}

function updateChatButton() {
    ui.chatButtons.update("scheduled-messages-toggle", {
        active: scheduleMode,
        color: scheduleMode ? "brand" : "default",
        tooltip: scheduleMode
            ? "Schedule Mode ON (next message schedules in 5m; click to turn off)"
            : "Schedule Message (toggle schedule mode)",
    });
}

const settings = definePluginSettings({
    maxMessagesPerMinute: {
        type: OptionType.SLIDER,
        description: "Max scheduled messages per channel that can fire in the same minute.",
        markers: [1, 2, 3, 4, 5],
        default: 3,
    },
    checkIntervalSeconds: {
        type: OptionType.SLIDER,
        description: "How often to check for messages to send (seconds).",
        markers: [5, 10, 15, 30, 60],
        default: 10,
        onChange: () => restartScheduler(),
    },
    showNotifications: {
        type: OptionType.BOOLEAN,
        description: "Show toast notifications when messages are sent.",
        default: true,
    },
    showPhantomMessages: {
        type: OptionType.BOOLEAN,
        description: "Show scheduled messages as phantom messages in chat.",
        default: true,
        onChange: () => syncPhantomAccessory(),
    },
});

definePlugin({
    name: "ScheduledMessages",
    description: "Schedule messages to be sent at a specific time or after a delay.",
    authors: [
        { name: "mmeta", id: "297075664530440192" },
        { name: "prism", id: "390884143749136386" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        running = true;
        cleanups.push(
            ui.chatButtons.add("scheduled-messages-toggle", {
                icon: "icons/Calendar.svg",
                label: "Schedule Message",
                tooltip: "Schedule Message (toggle schedule mode)",
                active: scheduleMode,
                color: scheduleMode ? "brand" : "default",
                onClick() {
                    scheduleMode = !scheduleMode;
                    updateChatButton();
                    native.showToast?.(
                        scheduleMode
                            ? "Schedule Mode ON: send a message to schedule it (5m default), or use /schedule <delay|HH:MM> <msg>."
                            : "Schedule Mode OFF.",
                        "info",
                    );
                },
            }),
            ui.headerBar.add("scheduled-messages-view", {
                icon: "icons/PaperClock.svg",
                label: "View Scheduled Messages",
                tooltip: "View Scheduled Messages",
                onClick: openViewScheduledModal,
            }),
        );
        syncPhantomAccessory();
        void checkDueMessages();
        restartScheduler();
    },

    stop() {
        running = false;
        if (timerId !== null) {
            clearInterval(timerId);
            timerId = null;
        }
        scheduleMode = false;
        sentTimestamps.clear();
        inFlightIds.clear();
        clearPhantomAccessory();
        while (cleanups.length) cleanups.pop()?.();
    },

    gateway: {
        MESSAGE_CREATE(msg: { channel_id?: string }) {
            if (!settings.store.showPhantomMessages || !msg?.channel_id) return;
            const next = loadQueue()[0];
            if (next && next.channelId === msg.channel_id) {
                syncPhantomAccessory();
            }
        },
        MESSAGE_DELETE(data: { channel_id?: string }) {
            if (!settings.store.showPhantomMessages || !data?.channel_id) return;
            const next = loadQueue()[0];
            if (next && next.channelId === data.channel_id) {
                syncPhantomAccessory();
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        if (!scheduleMode) return;
        const content = message.content?.trim();
        if (!content || content.startsWith("/")) return;
        scheduleMode = false;
        updateChatButton();

        const sendAt = Date.now() + 5 * 60_000;
        const res = scheduleMessage(channelId, content, sendAt);
        if (!res.ok) {
            native.showToast?.(res.error || "Could not schedule message.", "danger");
            return { cancel: true };
        }
        if (settings.store.showNotifications) {
            native.showToast?.(
                `Scheduled message [${res.item!.id}] for ${safeFormatTime(sendAt)} (5m).`,
                "success",
            );
        }
        return { cancel: true };
    },

    commands: [
        {
            name: "schedule",
            description: "Schedule a message or manage scheduled messages",
            usage: "/schedule <delay|HH:MM> <message> | /schedule list | /schedule sendnow <id> | /schedule reschedule <id> <delay|HH:MM> | /schedule cancel <id> | /schedule clear",
            execute(ctx) {
                const sub = (ctx.args[0] || "").trim();
                const subLower = sub.toLowerCase();

                if (!sub || subLower === "list") {
                    openViewScheduledModal();
                    const queue = loadQueue();
                    messages.sendBotMessage(
                        ctx.channelId,
                        queue.length === 0
                            ? "No scheduled messages pending."
                            : queue.map(m => `[${m.id}] ${getChannelLabel(m.channelId)} @ ${safeFormatTime(m.sendAt)}${formatRemaining(m.sendAt)}: ${m.content}`).join("\n"),
                    );
                    return { cancel: true };
                }

                if (subLower === "clear") {
                    saveQueue([]);
                    syncPhantomAccessory();
                    native.showToast?.("Cleared all scheduled messages.", "info");
                    return { cancel: true };
                }

                if (subLower === "cancel" || subLower === "remove") {
                    const id = (ctx.args[1] || "").trim();
                    const queue = loadQueue();
                    const next = queue.filter(m => m.id !== id);
                    if (next.length === queue.length) {
                        messages.sendBotMessage(ctx.channelId, `Scheduled message "${id}" not found.`);
                    } else {
                        saveQueue(next);
                        syncPhantomAccessory();
                        native.showToast?.(`Canceled scheduled message ${id}.`, "info");
                    }
                    return { cancel: true };
                }

                if (subLower === "reschedule") {
                    const id = (ctx.args[1] || "").trim();
                    const timeSpec = (ctx.args[2] || "").trim();
                    const newSendAt = timeSpec ? parseScheduleTime(timeSpec) : null;
                    if (!id || newSendAt === null) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /schedule reschedule <id> <delay|HH:MM|ISO>");
                        return { cancel: true };
                    }
                    const res = rescheduleMessage(id, newSendAt);
                    if (!res.ok) {
                        native.showToast?.(res.error || "Could not reschedule message.", "danger");
                    } else if (settings.store.showNotifications) {
                        native.showToast?.(`Rescheduled [${id}] for ${safeFormatDateTime(newSendAt)}.`, "success");
                    }
                    return { cancel: true };
                }

                if (subLower === "sendnow") {
                    const id = (ctx.args[1] || "").trim();
                    const queue = loadQueue();
                    const target = queue.find(m => m.id === id);
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, `Scheduled message "${id}" not found.`);
                        return { cancel: true };
                    }
                    if (inFlightIds.has(id)) {
                        messages.sendBotMessage(ctx.channelId, `Scheduled message "${id}" is already sending.`);
                        return { cancel: true };
                    }
                    inFlightIds.add(id);
                    void sendItem(target)
                        .then(sent => {
                            if (sent) {
                                saveQueue(loadQueue().filter(m => m.id !== id));
                                if (running) syncPhantomAccessory();
                            }
                        })
                        .finally(() => {
                            inFlightIds.delete(id);
                        });
                    return { cancel: true };
                }

                const text = ctx.rawArgs.trim().slice(sub.length).trim();
                const sendAt = parseScheduleTime(sub);
                if (sendAt === null || !text) {
                    native.showToast?.("Invalid delay/time. Use e.g. /schedule 10m hello or /schedule 14:30 meeting!", "warning");
                    return { cancel: true };
                }

                const res = scheduleMessage(ctx.channelId, text, sendAt);
                if (!res.ok) {
                    native.showToast?.(res.error || "Could not schedule message.", "danger");
                    return { cancel: true };
                }
                if (settings.store.showNotifications) {
                    native.showToast?.(`Scheduled message [${res.item!.id}] for ${safeFormatDateTime(sendAt)}.`, "success");
                }
                return { cancel: true };
            },
        },
    ],
});
