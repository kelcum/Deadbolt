const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    replaceMessageContents: {
        type: OptionType.BOOLEAN,
        description: "Replace timestamps in message contents",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;

const FORMAT_OPTIONS = [
    { label: "Relative (R)", value: "R" },
    { label: "Short Time (t)", value: "t" },
    { label: "Long Time (T)", value: "T" },
    { label: "Short Date (d)", value: "d" },
    { label: "Short Date/Time (s)", value: "s" },
    { label: "Long Date/Time (S)", value: "S" },
    { label: "Long Date (D)", value: "D" },
    { label: "Short Date + Time (f)", value: "f" },
    { label: "Full Date + Time (F)", value: "F" },
] as const;

const formats: readonly string[] = FORMAT_OPTIONS.map(o => o.value);
let pickerOpen = false;
let pickerTime = "";
let pickerFormat = "f";

function toDate(time: string): Date {
    const trimmed = time.trim();
    if (!trimmed) return new Date();
    if (/^-?\d+$/.test(trimmed)) return new Date(Number(trimmed) * 1000);
    if (/^\d{1,2}:\d{2}\s*(?:AM|PM)?$/i.test(trimmed)) {
        const normalized = trimmed.replace(/(\d)(AM|PM)$/i, "$1 $2");
        const today = new Date(`${new Date().toDateString()} ${normalized}`);
        if (!Number.isNaN(today.getTime())) {
            if (Date.now() > today.getTime()) today.setDate(today.getDate() + 1);
            return today;
        }
    }
    return new Date(trimmed);
}

function timestampTag(date: Date, format: string): string {
    return `<t:${Math.round(date.getTime() / 1000)}:${format}>`;
}

function pickerNode(): Equicord.UiNode {
    const date = toDate(pickerTime);
    const preview = Number.isNaN(date.getTime()) ? "Invalid date/time" : timestampTag(date, pickerFormat);
    return {
        type: "row",
        gap: 4,
        wrap: true,
        children: [
            {
                type: "input",
                id: "timestamp-input",
                value: pickerTime,
                placeholder: "YYYY-MM-DD HH:MM or Unix sec (blank = now)",
                action: "input",
            },
            {
                type: "select",
                id: "timestamp-format-select",
                value: pickerFormat,
                options: FORMAT_OPTIONS,
                action: "format-select",
            },
            {
                type: "button",
                id: "timestamp-date",
                label: "Clipboard",
                tooltip: "Load date/time from clipboard",
                icon: "icons/ClipboardList.svg",
                variant: "secondary",
                size: "small",
                action: "date",
            },
            {
                type: "button",
                id: "timestamp-copy",
                label: preview,
                tooltip: "Copy Discord timestamp tag",
                icon: "icons/Copy.svg",
                variant: "primary",
                size: "small",
                action: "copy",
            },
            {
                type: "button",
                id: "timestamp-close",
                label: "Close",
                tooltip: "Close timestamp picker",
                icon: "icons/XSmall.svg",
                variant: "secondary",
                size: "small",
                action: "close",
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
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "\\\\GGTyler\\\\", id: "143117463788191746" },
        { name: "Grzesiek11", id: "368475654662127616" },
    ],
    tags: ["Chat", "Commands"],
    settings,

    start() {
        removeBtn = ui.chatButtons.add("send-timestamp", {
            icon: "icons/Calendar.svg",
            label: "Insert Timestamp",
            tooltip: "Insert Timestamp",
            active: pickerOpen,
            color: pickerOpen ? "brand" : "default",
            onClick({ action, value }) {
                if (action === "close") {
                    pickerOpen = false;
                } else if (action === "input") {
                    pickerTime = value ?? "";
                } else if (action === "format-select") {
                    if (value && formats.includes(value)) pickerFormat = value;
                } else if (action === "date") {
                    const text = native.readClipboard?.().trim() ?? "";
                    if (!text || Number.isNaN(toDate(text).getTime())) {
                        native.showToast?.("Copy a valid ISO date/time or Unix timestamp first.", "warning");
                        return;
                    }
                    pickerTime = text;
                } else if (action === "format") {
                    pickerFormat = formats[(formats.indexOf(pickerFormat) + 1) % formats.length];
                } else if (action === "copy") {
                    const date = toDate(pickerTime);
                    if (Number.isNaN(date.getTime())) {
                        native.showToast?.("Enter a valid ISO date/time or Unix timestamp.", "warning");
                        return;
                    }
                    const tag = timestampTag(date, pickerFormat);
                    if (native.copyToClipboard?.(tag)) {
                        native.showToast?.(`Copied ${tag}`, "success");
                    }
                } else if (!action) {
                    pickerOpen = !pickerOpen;
                }
                ui.chatButtons.update("send-timestamp", {
                    active: pickerOpen,
                    color: pickerOpen ? "brand" : "default",
                    node: pickerOpen ? pickerNode() : (null as any),
                });
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        pickerOpen = false;
        pickerTime = "";
        pickerFormat = "f";
    },

    commands: [{
        name: "timestamp",
        description: "Insert a formatted Discord timestamp",
        usage: "/timestamp [R|t|T|d|s|S|D|f|F] [ISO date/time or Unix seconds]",
        execute(ctx) {
            const first = ctx.args[0];
            const format = first && formats.includes(first) ? first : "f";
            const time = format === first ? ctx.rawArgs.trim().slice(first.length).trim() : ctx.rawArgs.trim();
            const date = toDate(time);
            if (Number.isNaN(date.getTime())) return { reply: "Enter a valid ISO date/time or Unix timestamp." };
            return { content: timestampTag(date, format) };
        },
    }],

    onBeforeMessageSend(_, msg) {
        if (settings.store.replaceMessageContents) {
            msg.content = msg.content.replace(/`\d{1,2}:\d{2} ?(?:AM|PM)?`/gi, parseTime);
        }
    },
});
