import { getContextMessage } from "../viewRaw/messageContext";
import { timestampFromSnowflake } from "../shared/snowflake";

const { definePlugin, ui, stores, styles, messages, native } = equicord;

function snowflakeToDate(id: string): Date | null {
    if (!/^\d{17,20}$/.test(id)) return null;
    const ms = timestampFromSnowflake(id);
    return new Date(ms);
}

function isSameDay(a: Date, b: Date): boolean {
    return a.getFullYear() === b.getFullYear()
        && a.getMonth() === b.getMonth()
        && a.getDate() === b.getDate();
}

function pad2(n: number): string {
    return String(n).padStart(2, "0");
}

function safeFormatTime(date: Date): string {
    try {
        return date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
    } catch {
        return `${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
    }
}

function safeFormatDateTime(date: Date): string {
    try {
        return date.toLocaleString();
    } catch {
        return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())} ${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
    }
}

function formatReplyTimestamp(refDate: Date, baseDate: Date | null): string {
    if (baseDate && isSameDay(refDate, baseDate)) {
        return safeFormatTime(refDate);
    }
    return safeFormatDateTime(refDate);
}

let removeStyle: (() => void) | null = null;

definePlugin({
    name: "ReplyTimestamp",
    description: "Shows a timestamp on replied-message previews",
    tags: ["Chat", "Appearance"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],

    start() {
        removeStyle = styles.register(
            "vc-reply-timestamp",
            ".vc-reply-timestamp { margin-inline-end: 0.5rem; width: unset !important; }",
        );
    },

    stop() {
        removeStyle?.();
        removeStyle = null;
    },

    commands: [
        {
            name: "replytime",
            description: "Decode the timestamp of a message or the message it replied to",
            usage: "/replytime <messageId>",
            execute(ctx) {
                const msgId = (ctx.args[0] || "").trim();
                const msg = msgId ? stores.message(ctx.channelId, msgId) : undefined;
                const refId = msg?.referenced_message?.id || msg?.message_reference?.message_id || msgId;
                const refDate = msg?.referenced_message?.timestamp
                    ? new Date(msg.referenced_message.timestamp)
                    : refId
                        ? snowflakeToDate(String(refId))
                        : null;
                if (!refDate || Number.isNaN(refDate.getTime())) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /replytime <snowflakeId>");
                    return { cancel: true };
                }
                const baseDate = msg?.timestamp ? new Date(msg.timestamp) : null;
                const unix = Math.floor(refDate.getTime() / 1000);
                messages.sendBotMessage(
                    ctx.channelId,
                    `Message ${refId} timestamp: [${formatReplyTimestamp(refDate, baseDate)}] (${refDate.toISOString()} / <t:${unix}:F>)`,
                );
                return { cancel: true };
            },
        },
    ],
});
