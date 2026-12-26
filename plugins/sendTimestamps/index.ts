import { addChatBarButton } from "@api/ChatButtons";
import { definePluginSettings } from "@api/Settings";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import { timestampFormats, timestampMarkup } from "@utils/timestamps";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    replaceMessageContents: {
        type: OptionType.BOOLEAN,
        description: "Replace timestamps in message contents",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;

let picker: Equicord.CustomModalHandle | undefined;

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

function clock(date: Date) {
    return [date.getHours(), date.getMinutes()].map(part => String(part).padStart(2, "0")).join(":");
}

function localTimestamp(day: Date, time: string): number | undefined {
    const match = /^([01]?\d|2[0-3]):([0-5]\d)$/.exec(time.trim());
    if (!match) return;
    const hour = Number(match[1]);
    const minute = Number(match[2]);
    const date = new Date(day.getFullYear(), day.getMonth(), day.getDate(), hour, minute);
    // A skipped hour during a daylight saving change rolls forward in Date.
    if (date.getHours() !== hour || date.getMinutes() !== minute || date.getDate() !== day.getDate()) return;
    return date.getTime() / 1000;
}

function calendar(day: Date): Equicord.UiNode {
    const year = day.getFullYear();
    const month = day.getMonth();
    const first = (new Date(year, month, 1).getDay() + 6) % 7;
    const last = new Date(year, month + 1, 0).getDate();
    const cells: Equicord.UiNode[] = WEEKDAYS.map(text => ({
        type: "row", width: 44, justify: "center", children: [{ type: "text", text, color: "muted" }],
    }));
    for (let i = 1 - first; i <= last; i++) {
        cells.push(i < 1 ? { type: "row", width: 44, children: [] } : {
            type: "row", width: 44, paddingY: 4, justify: "center", radius: 6,
            background: i === day.getDate() ? "brand" : "active",
            action: "day:" + i,
            children: [{ type: "text", text: String(i), weight: 500 }],
        });
    }
    const weeks: Equicord.UiNode[] = [];
    for (let i = 0; i < cells.length; i += 7) {
        weeks.push({ type: "row", gap: 4, children: cells.slice(i, i + 7) });
    }
    return {
        type: "stack", gap: 4, children: [
            {
                type: "row", gap: 6, wrap: true, children: [
                    { type: "button", id: "previous-year", label: "−1 year", action: "month:-12", size: "small" },
                    { type: "button", id: "previous-month", label: "Prev", action: "month:-1", size: "small" },
                    { type: "heading", title: MONTHS[month] + " " + year },
                    { type: "button", id: "next-month", label: "Next", action: "month:1", size: "small" },
                    { type: "button", id: "next-year", label: "+1 year", action: "month:12", size: "small" },
                ],
            },
            ...weeks,
        ],
    };
}

function openPicker() {
    picker?.close();
    let day = new Date();
    let time = clock(day);
    let format = "f";
    function body(): Equicord.UiNode {
        const unix = localTimestamp(day, time);
        return {
            type: "scroll", id: "timestamp-picker", gap: 10, height: 560, reservedHeight: 196,
            children: [
                calendar(day),
                { type: "row", gap: 8, children: [
                    { type: "text", text: "Local time" },
                    { type: "input", id: "timestamp-time", value: time, placeholder: "HH:MM", action: "time" },
                    { type: "button", id: "now", label: "Now", action: "now" },
                ] },
                ...(unix === undefined
                    ? [{ type: "text" as const, text: "Enter a valid local time in HH:MM format.", color: "danger" }]
                    : timestampFormats(unix, format)),
            ],
        };
    }

    const modal = openModal({
        title: "Timestamp Picker",
        size: "lg",
        body: body(),
        footer: [
            { id: "timestamp-copy", label: "Copy", variant: "secondary", action: "copy" },
            { id: "timestamp-insert", label: "Insert", variant: "primary", action: "insert" },
        ],
        onAction(action, next) {
            if (picker !== modal) return;
            if (action === "copy" || action === "insert") {
                const unix = localTimestamp(day, time);
                if (unix === undefined) return;
                const text = timestampMarkup(unix, format);
                if (action === "copy") {
                    if (copyToClipboard?.(text)) showToast?.("Copied to clipboard!", "success");
                } else {
                    insertTextIntoChatInputBox(text + " ");
                    picker = undefined;
                    modal.close();
                }
                return;
            }
            if (action === "time") time = next ?? "";
            else if (action === "now") {
                day = new Date();
                time = clock(day);
            } else if (action.startsWith("month:")) {
                const month = day.getMonth() + Number(action.slice(6));
                const last = new Date(day.getFullYear(), month + 1, 0).getDate();
                day = new Date(day.getFullYear(), month, Math.min(day.getDate(), last), 12);
            } else if (action.startsWith("day:")) day.setDate(Number(action.slice(4)));
            else if (action.startsWith("format:")) format = action.slice(7);
            else return;
            modal.update({ body: body() });
        },
        onClose() {
            if (picker === modal) picker = undefined;
        },
    });
    if (modal.native) picker = modal;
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
            onClick: openPicker,
        });
    },

    stop() {
        picker?.close();
        picker = undefined;
        removeBtn?.();
        removeBtn = null;
    },

    onBeforeMessageSend(_, msg) {
        if (settings.store.replaceMessageContents) {
            msg.content = msg.content.replace(/`\d{1,2}:\d{2} ?(?:AM|PM)?`/gi, parseTime);
        }
    },
});
