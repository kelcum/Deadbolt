import { timestampFromSnowflake } from "../shared/snowflake";

const { OptionType, definePlugin, definePluginSettings, storage, native, ui, stores, styles } = equicord;

const HISTORY_KEY = "savedPositions";
const BUTTON_ID = "better-backreading";
const STYLE_ID = "better-backreading-style";
const TOOLTIP_CSS = `.vc-betterbackreading-tooltip {
    max-width: none;
    white-space: nowrap;
}`;
const MAX_AGE_MS = 90 * 24 * 60 * 60 * 1000;
const MAX_CHANNELS = 1000;

interface SavedEntry {
    messageId: string;
    updatedAt: number;
}

const SCROLL_MODES = [
    { label: "Saved Position > Latest Message", value: "savedLatest" },
    { label: "Saved Position > Oldest Unread > Latest Message", value: "saved" },
    { label: "Oldest Unread > Latest Message", value: "unread" },
    { label: "Latest Message", value: "bottom" },
    { label: "Discord Default", value: "default" },
] as const;

const readAckByChannel = new Map<string, string>();
const latestMessageByChannel = new Map<string, string>();

let running = false;
let validating = false;
let removeBtn: (() => void) | undefined;
let removeMenu: (() => void) | undefined;
let removeStyle: (() => void) | undefined;

function isValidSnowflake(value: unknown): value is string {
    return typeof value === "string" && /^[1-9]\d{0,19}$/.test(value) && BigInt(value) <= 18446744073709551615n;
}

function snowflakeTimestamp(id: string): number {
    if (!isValidSnowflake(id)) return NaN;
    return timestampFromSnowflake(id);
}

function compareSnowflakes(a: string, b: string): number {
    const ba = BigInt(a);
    const bb = BigInt(b);
    return ba === bb ? 0 : ba > bb ? 1 : -1;
}

function boundedInteger(value: string | number, min: number, max: number, fallback: number): number {
    const parsed = Number(value);
    return Math.min(max, Math.max(min, Math.round(Number.isFinite(parsed) ? parsed : fallback)));
}

function getUnreadPosition(channelId: string): string | undefined {
    const ackId = readAckByChannel.get(channelId);
    if (!ackId || !isValidSnowflake(ackId)) return undefined;
    const latest = latestMessageByChannel.get(channelId) ?? stores.channel(channelId)?.last_message_id;
    if (isValidSnowflake(latest) && compareSnowflakes(ackId, latest) >= 0) return undefined;
    const ts = snowflakeTimestamp(ackId);
    const maxMinutes = boundedInteger(settings.store.maximumLastReadAge, 0, 5256000, 10080);
    if (!Number.isFinite(ts) || (maxMinutes > 0 && Date.now() - ts > maxMinutes * 60_000)) return undefined;
    return ackId;
}

function getLatestMessageId(channelId: string): string | undefined {
    const tracked = latestMessageByChannel.get(channelId);
    if (tracked && isValidSnowflake(tracked)) return tracked;
    const chLast = stores.channel(channelId)?.last_message_id;
    if (isValidSnowflake(chLast)) return chLast;
    const cached = stores.messages(channelId, 1);
    const last = cached.length ? cached[cached.length - 1]?.id : undefined;
    return isValidSnowflake(last) ? last : undefined;
}

function resolveOpeningMessageId(channelId: string): string | undefined {
    const mode = settings.store.channelOpenScrollMode;
    const saved = readHistory()[channelId]?.messageId;
    const unread = getUnreadPosition(channelId);
    const latest = getLatestMessageId(channelId);
    switch (mode) {
        case "savedLatest":
            return saved ?? latest;
        case "saved":
            return saved ?? unread ?? latest;
        case "unread":
            return unread ?? latest;
        case "bottom":
            return latest;
        default:
            return saved;
    }
}

function historyStorageKey(): string {
    const uid = stores.me()?.id;
    return isValidSnowflake(uid) ? `${HISTORY_KEY}:${uid}` : HISTORY_KEY;
}

function readHistory(): Record<string, SavedEntry> {
    const key = historyStorageKey();
    const raw = storage.get<Record<string, string | SavedEntry>>(key)
        ?? (key !== HISTORY_KEY ? storage.get<Record<string, string | SavedEntry>>(HISTORY_KEY, {}) : {});
    const now = Date.now();
    const out: Record<string, SavedEntry> = {};
    for (const [cid, val] of Object.entries(raw ?? {})) {
        if (!isValidSnowflake(cid)) continue;
        if (typeof val === "string" && isValidSnowflake(val)) {
            out[cid] = { messageId: val, updatedAt: now };
        } else if (val && typeof val === "object" && isValidSnowflake(val.messageId) && typeof val.updatedAt === "number" && val.updatedAt >= now - MAX_AGE_MS) {
            out[cid] = { messageId: val.messageId, updatedAt: Math.min(now, val.updatedAt) };
        }
    }
    return out;
}

function writeHistory(entries: Record<string, SavedEntry>): void {
    const now = Date.now();
    const pruned = Object.fromEntries(
        Object.entries(entries)
            .filter(([, entry]) => entry.updatedAt >= now - MAX_AGE_MS)
            .sort(([, a], [, b]) => b.updatedAt - a.updatedAt)
            .slice(0, MAX_CHANNELS),
    );
    storage.set(historyStorageKey(), pruned as unknown as Equicord.Json);
}

function deleteChannelHistory(channelId: string): void {
    if (!isValidSnowflake(channelId)) return;
    const entries = readHistory();
    if (!(channelId in entries)) return;
    delete entries[channelId];
    writeHistory(entries);
}

function validateIntegerSetting(
    key: "imageScrollMargin" | "messageLoadBuffer" | "messageCount" | "maximumLastReadAge",
    value: string,
    min: number,
    max: number,
    fallback: string,
): void {
    if (validating) return;
    const trimmed = String(value ?? "").trim();
    const parsed = /^\d+$/.test(trimmed) ? Number(trimmed) : NaN;
    if (Number.isInteger(parsed) && parsed >= min && parsed <= max) return;
    native.showToast?.(`Enter a whole number from ${min} to ${max}.`, "warning");
    validating = true;
    try {
        settings.store[key] = fallback;
    } finally {
        validating = false;
    }
}

function openingPosition(): string {
    return SCROLL_MODES.find(mode => mode.value === settings.store.channelOpenScrollMode)?.label ?? "Discord Default";
}

function updateButtonState(): void {
    if (!removeBtn) return;
    const active = settings.store.channelOpenScrollMode !== "default";
    ui.chatButtons.update(BUTTON_ID, {
        tooltip: openingPosition(),
        active,
        color: active ? "brand" : "default",
    });
}

function syncButton(): void {
    if (!running || !settings.store.addChatbarButton) {
        removeBtn?.();
        removeBtn = undefined;
        return;
    }
    if (removeBtn) {
        updateButtonState();
        return;
    }
    const active = settings.store.channelOpenScrollMode !== "default";
    removeBtn = ui.chatButtons.add(BUTTON_ID, {
        icon: "icons/Clock.svg",
        tooltip: openingPosition(),
        label: "Channel Opening Position",
        active,
        color: active ? "brand" : "default",
        onClick() {
            const current = settings.store.channelOpenScrollMode;
            const idx = SCROLL_MODES.findIndex(mode => mode.value === current);
            const next = SCROLL_MODES[(idx + 1) % SCROLL_MODES.length];
            settings.store.channelOpenScrollMode = next.value;
            updateButtonState();
            native.showToast?.(`Channel opening position: ${next.label}`, "info");
        },
    });
}

const settings = definePluginSettings({
    imageScrollMargin: {
        type: OptionType.STRING,
        description: "How far ahead to load images, in pixels (300-3000).",
        default: "1500",
        restartNeeded: true,
        onChange: v => validateIntegerSetting("imageScrollMargin", v, 300, 3000, "1500"),
    },
    messageLoadBuffer: {
        type: OptionType.STRING,
        description: "How far ahead to fetch more messages, in pixels (500-3000).",
        default: "1500",
        restartNeeded: true,
        onChange: v => validateIntegerSetting("messageLoadBuffer", v, 500, 3000, "1500"),
    },
    useDiscordMessageCount: {
        type: OptionType.BOOLEAN,
        description: "Let Discord choose how many messages to fetch based on your window and chat settings.",
        default: true,
    },
    messageCount: {
        type: OptionType.STRING,
        description: "How many messages to fetch per history request when the dynamic count is disabled (30-100).",
        default: "50",
        onChange: v => validateIntegerSetting("messageCount", v, 30, 100, "50"),
    },
    channelOpenScrollMode: {
        type: OptionType.SELECT,
        description:
            'Where in the chat history to open channels. If you leave within 5 messages of the latest, "Saved Position" is considered unset and the next fallback is used. If your last-read message is older than the maximum age below, the channel is considered abandoned and "Oldest Unread" is considered unset.',
        options: [
            { label: "Saved Position > Latest Message", value: "savedLatest" },
            { label: "Saved Position > Oldest Unread > Latest Message", value: "saved", default: true },
            { label: "Oldest Unread > Latest Message", value: "unread" },
            { label: "Latest Message", value: "bottom" },
            { label: "Discord Default", value: "default" },
        ],
        onChange: updateButtonState,
    },
    maximumLastReadAge: {
        type: OptionType.STRING,
        description: 'Maximum age of your last-read message, in minutes, to use the "Oldest Unread" fallback. Set to 0 for unlimited.',
        default: "10080",
        onChange: v => validateIntegerSetting("maximumLastReadAge", v, 0, 5256000, "10080"),
    },
    showJumpToPresentSooner: {
        type: OptionType.BOOLEAN,
        description: "Shows the Jump To Present button when scrolled 5 or more messages above the latest.",
        default: true,
    },
    addChatbarButton: {
        type: OptionType.BOOLEAN,
        description: "Adds a chatbar button to quickly switch channel opening position.",
        default: false,
        onChange: syncButton,
    },
    clearSavedHistory: {
        type: OptionType.COMPONENT,
        description: "Clears local backreading progress which is tracked to restore scroll position after reloads.",
        render(): Equicord.UiNode {
            const count = Object.keys(readHistory()).length;
            return {
                type: "row",
                justify: "between",
                children: [
                    { type: "text", text: `Saved channel positions: ${count}`, size: 12, color: "muted" },
                    { type: "button", id: "bb-clear", label: "Clear", variant: "danger_secondary", action: "clear" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "clear") {
                storage.set(historyStorageKey(), {});
                if (historyStorageKey() !== HISTORY_KEY) storage.delete(HISTORY_KEY);
                native.showToast?.("Cleared saved backreading history.", "success");
            }
        },
    },
});

definePlugin({
    name: "BetterBackreading",
    description: "Improve backreading with earlier message loading and less rubberbanding.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Etorix", id: "94597845868355584" }],
    settings,

    start() {
        running = true;
        removeStyle = styles.register(STYLE_ID, TOOLTIP_CSS);
        syncButton();
        removeMenu = ui.contextMenus.add("message", {
            id: "better-backreading-save",
            icon: "icons/Pin.svg",
            label: "Save Reading Position",
            onClick({ channelId, messageId }) {
                if (!channelId || !messageId || !isValidSnowflake(channelId) || !isValidSnowflake(messageId)) return;
                const entries = readHistory();
                entries[channelId] = { messageId, updatedAt: Date.now() };
                writeHistory(entries);
                native.showToast?.("Saved reading position for this channel.", "success");
            },
        });
    },

    stop() {
        running = false;
        removeBtn?.();
        removeMenu?.();
        removeStyle?.();
        removeBtn = removeMenu = removeStyle = undefined;
        readAckByChannel.clear();
        latestMessageByChannel.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            const readEntries = Array.isArray(data?.read_state)
                ? data.read_state
                : Array.isArray(data?.read_state?.entries)
                    ? data.read_state.entries
                    : [];
            for (const rs of readEntries) {
                if (isValidSnowflake(rs?.id) && isValidSnowflake(rs?.last_message_id)) {
                    readAckByChannel.set(rs.id, rs.last_message_id);
                }
            }
        },
        MESSAGE_ACK(data: { channel_id?: string; message_id?: string; }) {
            if (isValidSnowflake(data?.channel_id) && isValidSnowflake(data?.message_id)) {
                readAckByChannel.set(data.channel_id, data.message_id);
            }
        },
        MESSAGE_CREATE(data: { channel_id?: string; id?: string; }) {
            if (isValidSnowflake(data?.channel_id) && isValidSnowflake(data?.id)) {
                const prev = latestMessageByChannel.get(data.channel_id);
                if (!prev || compareSnowflakes(data.id, prev) > 0) {
                    latestMessageByChannel.set(data.channel_id, data.id);
                }
            }
        },
        CHANNEL_DELETE(channel: { id?: string; }) {
            if (channel?.id) {
                const cid = String(channel.id);
                readAckByChannel.delete(cid);
                latestMessageByChannel.delete(cid);
                deleteChannelHistory(cid);
            }
        },
        THREAD_DELETE(channel: { id?: string; }) {
            if (channel?.id) {
                const cid = String(channel.id);
                readAckByChannel.delete(cid);
                latestMessageByChannel.delete(cid);
                deleteChannelHistory(cid);
            }
        },
    },

    commands: [{
        name: "backread",
        description: "Jump to the saved reading position in the current channel",
        usage: "/backread",
        execute({ channelId }) {
            const targetId = resolveOpeningMessageId(channelId);
            if (!targetId) return { reply: "Right-click a message to save a reading position." };
            if (!native.openExternal) return { reply: "Opening Discord links is unavailable on this build." };
            const guildId = stores.channel(channelId)?.guild_id ?? "@me";
            native.openExternal(`discord://-/channels/${guildId}/${channelId}/${targetId}`);
            return { cancel: true };
        },
    }],
});
