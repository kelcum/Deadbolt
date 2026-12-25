import { addChatBarButton } from "@api/ChatButtons";
import { definePluginSettings } from "@api/Settings";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    replaceMessageContents: {
        type: OptionType.BOOLEAN,
        description: "Replace timestamps in message contents",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;

const FORMATS = ["R", "t", "T", "d", "s", "S", "D", "f", "F"] as const;

function formatTimestamp(value: Date, format: string): string {
    return `<t:${Math.round(value.getTime() / 1000)}:${format}>`;
}

function pickerBody(value: Date, format: string): Equicord.UiNode {
    const year = value.getFullYear(), month = value.getMonth();
    const days = new Date(year, month + 1, 0).getDate();
    const fields: Equicord.UiNode[] = [];
    for (const [id, current, start, count] of [
        ["year", year, 1970, 131], ["month", month + 1, 1, 12], ["day", value.getDate(), 1, days],
        ["hour", value.getHours(), 0, 24], ["minute", value.getMinutes(), 0, 60],
    ] as const) {
        fields.push({
            type: "select", id, action: id, value: String(current),
            options: Array.from({ length: count }, (_, i) => ({
                label: id === "month" ? new Date(year, i, 1).toDateString().split(" ")[1] : String(start + i).padStart(2, "0"),
                value: String(start + i),
            })),
        });
    }
    return {
        type: "stack",
        gap: 12,
        children: [
            { type: "row", gap: 6, children: fields.slice(0, 3) },
            { type: "row", gap: 6, children: [fields[3], { type: "text", text: ":" }, fields[4]] },
            { type: "heading", title: "Format" },
            {
                type: "row",
                gap: 8,
                wrap: true,
                children: FORMATS.map(f => ({
                    type: "row" as const,
                    width: 196,
                    justify: "center" as const,
                    paddingX: 12,
                    paddingY: 8,
                    radius: 8,
                    background: f === format ? "brand" : "active",
                    action: `format:${f}`,
                    children: [{ type: "markdown" as const, text: formatTimestamp(value, f), size: 13, weight: 500 }],
                })),
            },
            {
                type: "row",
                gap: 6,
                children: [
                    { type: "text", text: "Raw Markdown:", size: 15, weight: 700 },
                    { type: "code", text: formatTimestamp(value, format) },
                ],
            },
        ],
    };
}

function parseTime(time: string) {
    const cleanTime = time.slice(1, -1).replace(/(\d)(AM|PM)$/i, "$1 $2");

    const date = new Date(`${new Date().toDateString()} ${cleanTime}`);
    if (Number.isNaN(date.getTime())) return time;

    // tomorrow can be 23 or 25 hours away across dst changes
    if (Date.now() > date.getTime()) date.setDate(date.getDate() + 1);

    return `<t:${Math.round(date.getTime() / 1000)}:t>`;
}

definePlugin({
    name: "SendTimestamps",
    description: "Send timestamps easily via chat box button & text shortcuts. Read the extended description!",
    authors: [Devs.Ven, Devs.Tyler, Devs.Grzesiek11],
    isVencord: true,
    tags: ["Chat", "Commands"],
    settings,

    start() {
        removeBtn = addChatBarButton("send-timestamp", {
            chat: "any",
            icon: "icons/Calendar.svg",
            tooltip: "Insert Timestamp",
            onClick() {
                const value = new Date();
                value.setSeconds(0, 0);
                let format = "f";
                const modal = openModal({
                    title: "Timestamp Picker",
                    body: pickerBody(value, format),
                    footer: [
                        { id: "timestamp-copy", label: "Copy", variant: "secondary", action: "copy" },
                        { id: "timestamp-insert", label: "Insert", variant: "primary", action: "insert" },
                    ],
                    onAction(action, next) {
                        if (action === "copy") {
                            if (copyToClipboard?.(formatTimestamp(value, format))) showToast?.("Copied to clipboard!", "success");
                            return;
                        }
                        if (action === "insert") {
                            insertTextIntoChatInputBox(formatTimestamp(value, format) + " ");
                            modal.close();
                            return;
                        }
                        if (action.startsWith("format:")) format = action.slice(7);
                        else {
                            const n = Number(next);
                            if (!Number.isInteger(n)) return;
                            if (action === "year" || action === "month") {
                                const year = action === "year" ? n : value.getFullYear();
                                const month = action === "month" ? n - 1 : value.getMonth();
                                const last = new Date(year, month + 1, 0).getDate();
                                value.setFullYear(year, month, Math.min(value.getDate(), last));
                            } else if (action === "day") value.setDate(n);
                            else if (action === "hour") value.setHours(n);
                            else if (action === "minute") value.setMinutes(n);
                        }
                        modal.update({ body: pickerBody(value, format) });
                    },
                });
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    onBeforeMessageSend(_, msg) {
        if (settings.store.replaceMessageContents) {
            msg.content = msg.content.replace(/`\d{1,2}:\d{2} ?(?:AM|PM)?`/gi, parseTime);
        }
    },
});
