import { timestampFromSnowflake } from "../shared/snowflake";

const { OptionType, definePlugin, definePluginSettings, storage, messages, native, stores, ui } = equicord;

const FORMATS_KEY = "formats";
const LEGACY_FORMAT_KEY = "cozyFormat";

let previewCompact = false;
let removeContextMenu: (() => void) | null = null;

interface TimeFormatMeta {
    key: keyof TimestampFormats;
    name: string;
    description: string;
    default: string;
    offset: number;
}

interface TimestampFormats {
    cozyFormat: string;
    compactFormat: string;
    tooltipFormat: string;
    ariaLabelFormat: string;
    sameDayFormat: string;
    lastDayFormat: string;
    lastWeekFormat: string;
    sameElseFormat: string;
}

const TIME_FORMATS: readonly TimeFormatMeta[] = [
    { key: "cozyFormat", name: "Cozy mode", description: "Time format to use in messages on cozy mode", default: "[calendar]", offset: 0 },
    { key: "compactFormat", name: "Compact mode", description: "Time format on compact mode and hovering messages", default: "LT", offset: 0 },
    { key: "tooltipFormat", name: "Tooltip", description: "Time format to use on tooltips", default: "LLLL • [relative]", offset: 0 },
    { key: "ariaLabelFormat", name: "Aria label", description: "Time format to use on aria labels", default: "[calendar]", offset: 0 },
    { key: "sameDayFormat", name: "Same day", description: "[calendar] format for today", default: "[Today at] HH:mm:ss", offset: 0 },
    { key: "lastDayFormat", name: "Last day", description: "[calendar] format for yesterday", default: "[Yesterday at] HH:mm:ss", offset: -86_400_000 },
    { key: "lastWeekFormat", name: "Last week", description: "[calendar] format for within the last week", default: "ddd DD.MM.YYYY HH:mm:ss", offset: -86_400_000 * 6 },
    { key: "sameElseFormat", name: "Older date", description: "[calendar] format for older dates", default: "ddd DD.MM.YYYY HH:mm:ss", offset: -86_400_000 * 31 },
];

const DEFAULT_FORMATS: TimestampFormats = {
    cozyFormat: "[calendar]",
    compactFormat: "LT",
    tooltipFormat: "LLLL • [relative]",
    ariaLabelFormat: "[calendar]",
    sameDayFormat: "[Today at] HH:mm:ss",
    lastDayFormat: "[Yesterday at] HH:mm:ss",
    lastWeekFormat: "ddd DD.MM.YYYY HH:mm:ss",
    sameElseFormat: "ddd DD.MM.YYYY HH:mm:ss",
};

const DAYS_FULL = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DAYS_SHORT = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS_FULL = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTHS_SHORT = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

function getFormats(): TimestampFormats {
    const saved = storage.get<Partial<TimestampFormats> | null>(FORMATS_KEY, null);
    const legacy = storage.get<string | null>(LEGACY_FORMAT_KEY, null);
    return {
        ...DEFAULT_FORMATS,
        ...(legacy && !saved?.cozyFormat ? { cozyFormat: legacy } : {}),
        ...(saved && typeof saved === "object" ? saved : {}),
    };
}

function saveFormats(next: TimestampFormats): void {
    storage.set(FORMATS_KEY, next as unknown as Equicord.Json);
    storage.set(LEGACY_FORMAT_KEY, next.cozyFormat);
}

function pad2(n: number): string {
    return String(n).padStart(2, "0");
}

function shouldFloorRelative(): boolean {
    try {
        return Boolean(native.getDebugInfo?.()?.enabledPlugins?.includes("DontRoundMyTimestamps"));
    } catch {
        return false;
    }
}

function formatRelative(date: Date, now = new Date()): string {
    const diffSec = Math.floor((now.getTime() - date.getTime()) / 1000);
    const future = diffSec < 0;
    const abs = Math.abs(diffSec);
    const roundFn = shouldFloorRelative() ? Math.floor : Math.round;
    let unit: string;
    if (abs < 60) {
        unit = abs === 1 ? "a second" : `${abs} seconds`;
    } else if (abs < 3600) {
        const m = Math.max(1, Math.floor(abs / 60));
        unit = m === 1 ? "a minute" : `${m} minutes`;
    } else if (abs < 86400) {
        const h = Math.max(1, roundFn(abs / 3600));
        unit = h === 1 ? "an hour" : `${h} hours`;
    } else if (abs < 2_592_000) {
        const d = Math.max(1, roundFn(abs / 86400));
        unit = d === 1 ? "a day" : `${d} days`;
    } else if (abs < 31_536_000) {
        const mo = Math.max(1, roundFn(abs / 2_592_000));
        unit = mo === 1 ? "a month" : `${mo} months`;
    } else {
        const y = Math.max(1, roundFn(abs / 31_536_000));
        unit = y === 1 ? "a year" : `${y} years`;
    }
    return future ? `in ${unit}` : `${unit} ago`;
}

function ordinal(n: number): string {
    const mod100 = n % 100;
    if (mod100 >= 11 && mod100 <= 13) return `${n}th`;
    switch (n % 10) {
        case 1: return `${n}st`;
        case 2: return `${n}nd`;
        case 3: return `${n}rd`;
        default: return `${n}th`;
    }
}

function formatTzOffset(d: Date, colon: boolean): string {
    const offsetMin = -d.getTimezoneOffset();
    const sign = offsetMin >= 0 ? "+" : "-";
    const abs = Math.abs(offsetMin);
    const hh = pad2(Math.floor(abs / 60));
    const mm = pad2(abs % 60);
    return colon ? `${sign}${hh}:${mm}` : `${sign}${hh}${mm}`;
}

function formatMomentRaw(d: Date, pattern: string): string {
    const year = d.getFullYear();
    const month = d.getMonth();
    const day = d.getDate();
    const dow = d.getDay();
    const h24 = d.getHours();
    const h12 = h24 % 12 || 12;
    const min = d.getMinutes();
    const sec = d.getSeconds();
    const ms = d.getMilliseconds();
    const ampm = h24 < 12 ? "AM" : "PM";

    const tokenRe = /\[([^\]]*)\]|YYYY|YY|MMMM|MMM|MM|M|dddd|ddd|dd|Do|DD|D|HH|H|hh|h|kk|k|mm|m|ss|s|SSS|A|a|LLLL|LLL|LL|LTS|LT|L|llll|lll|ll|l|ZZ|Z|X|x/g;
    return pattern.replace(tokenRe, (tok, escaped: string | undefined) => {
        if (escaped !== undefined) return escaped;
        switch (tok) {
            case "YYYY": return String(year);
            case "YY": return String(year).slice(-2);
            case "MMMM": return MONTHS_FULL[month];
            case "MMM": return MONTHS_SHORT[month];
            case "MM": return pad2(month + 1);
            case "M": return String(month + 1);
            case "dddd": return DAYS_FULL[dow];
            case "ddd": return DAYS_SHORT[dow];
            case "dd": return DAYS_SHORT[dow].slice(0, 2);
            case "Do": return ordinal(day);
            case "DD": return pad2(day);
            case "D": return String(day);
            case "HH": return pad2(h24);
            case "H": return String(h24);
            case "hh": return pad2(h12);
            case "h": return String(h12);
            case "kk": return pad2(h24 === 0 ? 24 : h24);
            case "k": return String(h24 === 0 ? 24 : h24);
            case "mm": return pad2(min);
            case "m": return String(min);
            case "ss": return pad2(sec);
            case "s": return String(sec);
            case "SSS": return String(ms).padStart(3, "0");
            case "A": return ampm;
            case "a": return ampm.toLowerCase();
            case "LT": return `${h12}:${pad2(min)} ${ampm}`;
            case "LTS": return `${h12}:${pad2(min)}:${pad2(sec)} ${ampm}`;
            case "L": return `${pad2(month + 1)}/${pad2(day)}/${year}`;
            case "l": return `${month + 1}/${day}/${year}`;
            case "LL": return `${MONTHS_FULL[month]} ${day}, ${year}`;
            case "ll": return `${MONTHS_SHORT[month]} ${day}, ${year}`;
            case "LLL": return `${MONTHS_FULL[month]} ${day}, ${year} ${h12}:${pad2(min)} ${ampm}`;
            case "lll": return `${MONTHS_SHORT[month]} ${day}, ${year} ${h12}:${pad2(min)} ${ampm}`;
            case "LLLL": return `${DAYS_FULL[dow]}, ${MONTHS_FULL[month]} ${day}, ${year} ${h12}:${pad2(min)} ${ampm}`;
            case "llll": return `${DAYS_SHORT[dow]}, ${MONTHS_SHORT[month]} ${day}, ${year} ${h12}:${pad2(min)} ${ampm}`;
            case "Z": return formatTzOffset(d, true);
            case "ZZ": return formatTzOffset(d, false);
            case "X": return String(Math.floor(d.getTime() / 1000));
            case "x": return String(d.getTime());
            default: return tok;
        }
    });
}

function resolveMessageDate(channelId?: string, messageId?: string): Date | null {
    if (channelId && messageId) {
        const msg = stores.message(channelId, messageId);
        if (typeof msg?.timestamp === "string") {
            const parsed = Date.parse(msg.timestamp);
            if (Number.isFinite(parsed)) return new Date(parsed);
        }
    }
    if (messageId && /^\d{17,20}$/.test(messageId)) {
        try {
            const ms = timestampFromSnowflake(messageId);
            if (Number.isFinite(ms) && ms > 0) return new Date(ms);
        } catch {
            // Invalid snowflake
        }
    }
    return null;
}

function formatCalendar(date: Date, fmts: TimestampFormats, now = new Date()): string {
    const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
    const startOfTarget = new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
    const dayDiff = Math.round((startOfTarget - startOfToday) / 86_400_000);
    let template: string;
    if (dayDiff === 0) template = fmts.sameDayFormat || DEFAULT_FORMATS.sameDayFormat;
    else if (dayDiff === -1) template = fmts.lastDayFormat || DEFAULT_FORMATS.lastDayFormat;
    else if (dayDiff < -1 && dayDiff >= -6) template = fmts.lastWeekFormat || DEFAULT_FORMATS.lastWeekFormat;
    else template = fmts.sameElseFormat || DEFAULT_FORMATS.sameElseFormat;
    return formatMomentRaw(date, template);
}

function formatTimestamp(date: Date, formatTemplate: string, fmts = getFormats()): string {
    return formatMomentRaw(date, formatTemplate)
        .replace("calendar", () => formatCalendar(date, fmts))
        .replace("relative", () => formatRelative(date));
}

function renderTimestamp(date: Date, mode: "cozy" | "compact" | "tooltip" | "ariaLabel"): string {
    const fmts = getFormats();
    const template = mode === "cozy"
        ? fmts.cozyFormat
        : mode === "compact"
            ? fmts.compactFormat
            : mode === "tooltip"
                ? fmts.tooltipFormat
                : fmts.ariaLabelFormat;
    return formatTimestamp(date, template || DEFAULT_FORMATS[`${mode}Format`], fmts);
}

const settings = definePluginSettings({
    formats: {
        type: OptionType.COMPONENT,
        description: "Customize the timestamp formats",
        render(): Equicord.UiNode {
            const fmts = getFormats();
            const now = Date.now();
            const mode: "cozy" | "compact" = previewCompact ? "compact" : "cozy";
            const children: Equicord.UiNode[] = [
                {
                    type: "card",
                    gap: 4,
                    padding: 10,
                    bordered: true,
                    children: [
                        { type: "heading", title: `Live Preview (${mode} mode)`, description: "Supports Moment.js tokens plus [calendar] and [relative]" },
                        { type: "text", text: `Today: ${renderTimestamp(new Date(now), mode)}`, color: "text" },
                        { type: "text", text: `Yesterday: ${renderTimestamp(new Date(now - 86_400_000), mode)}`, color: "muted" },
                        { type: "text", text: `Last week: ${renderTimestamp(new Date(now - 86_400_000 * 6), mode)}`, color: "muted" },
                        { type: "text", text: `Older: ${renderTimestamp(new Date(now - 86_400_000 * 31), mode)}`, color: "muted" },
                        { type: "text", text: `Tooltip: ${renderTimestamp(new Date(now), "tooltip")}`, color: "muted" },
                        {
                            type: "row",
                            gap: 8,
                            children: [
                                {
                                    type: "button",
                                    id: "ct-toggle-mode",
                                    label: `Switch to ${previewCompact ? "Cozy" : "Compact"} Mode`,
                                    icon: "icons/Eye.svg",
                                    variant: "secondary",
                                    size: "small",
                                    action: "toggle-mode",
                                },
                            ],
                        },
                    ],
                },
            ];

            for (const meta of TIME_FORMATS) {
                if (meta.key === "sameDayFormat") {
                    children.push(
                        { type: "divider" },
                        { type: "heading", title: "Calendar formats", description: "How to format the [calendar] value if used in the above timestamps." },
                    );
                }
                children.push(
                    { type: "text", text: `${meta.name} — ${meta.description}`, weight: 600 },
                    {
                        type: "input",
                        id: `ct-${meta.key}`,
                        value: fmts[meta.key],
                        placeholder: meta.default,
                        action: `set:${meta.key}`,
                    },
                );
            }

            children.push({
                type: "row",
                gap: 8,
                children: [
                    { type: "button", id: "ct-reset", label: "Reset Defaults", icon: "icons/Retry.svg", variant: "secondary", action: "reset" },
                ],
            });

            return { type: "stack", gap: 6, children };
        },
        onAction(action: string, value?: string) {
            if (action === "toggle-mode") {
                previewCompact = !previewCompact;
                return;
            }
            if (action === "reset") {
                saveFormats({ ...DEFAULT_FORMATS });
                native.showToast?.("CustomTimestamps: reset to defaults");
                return;
            }
            if (action === "set-format" && typeof value === "string") {
                const fmts = getFormats();
                fmts.cozyFormat = value.trim() || DEFAULT_FORMATS.cozyFormat;
                saveFormats(fmts);
                return;
            }
            if (action.startsWith("set:") && typeof value === "string") {
                const key = action.slice(4) as keyof TimestampFormats;
                if (key in DEFAULT_FORMATS) {
                    const fmts = getFormats();
                    fmts[key] = value.trim() || DEFAULT_FORMATS[key];
                    saveFormats(fmts);
                }
            }
        },
    },
});

definePlugin({
    name: "CustomTimestamps",
    description: "Custom timestamps on messages and tooltips",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "rini", id: "0" },
        { name: "nvhhr", id: "165098921071345666" },
        { name: "Suffocate", id: "772601756776923187" },
        { name: "Obsidian", id: "683171006717755446" },
    ],
    settings,

    start() {
        removeContextMenu = ui.contextMenus.add("message", {
            id: "custom-timestamps-inspect",
            label: "Show Custom Timestamp",
            icon: "icons/Clock.svg",
            onClick(event) {
                const d = resolveMessageDate(event.channelId, event.messageId);
                if (!d) {
                    native.showToast?.("Could not resolve message timestamp.", "warning");
                    return;
                }
                const cozy = renderTimestamp(d, "cozy");
                const tooltip = renderTimestamp(d, "tooltip");
                native.copyToClipboard?.(tooltip);
                native.showToast?.(`${cozy} (${tooltip})`, "info");
            },
        });
    },

    stop() {
        removeContextMenu?.();
        removeContextMenu = null;
        previewCompact = false;
    },

    commands: [
        {
            name: "fmtdate",
            description: "Format the current time (or a unix timestamp in seconds) using your CustomTimestamps pattern",
            usage: "/fmtdate [unixSeconds] [cozy|compact|tooltip|ariaLabel]",
            execute(ctx) {
                const raw = ctx.args[0];
                const modeArg = (ctx.args[1] || "cozy") as "cozy" | "compact" | "tooltip" | "ariaLabel";
                const d = raw && /^\d+$/.test(raw) ? new Date(Number(raw) * 1000) : new Date();
                const mode = modeArg === "compact" || modeArg === "tooltip" || modeArg === "ariaLabel" ? modeArg : "cozy";
                messages.sendBotMessage(ctx.channelId, renderTimestamp(d, mode));
                return { cancel: true };
            },
        },
    ],
});
