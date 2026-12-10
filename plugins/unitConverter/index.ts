import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native } = equicord;

const POPOVER_ID = "unit-converter";
const MAX_ACCESSORIES = 100;
const accessoryDisposers = new Map<string, () => void>();
let running = false;

const settings = definePluginSettings({
    myUnits: {
        type: OptionType.SELECT,
        description: "the units you use and want things converted to. defaults to imperial",
        options: [
            { default: true, label: "Imperial", value: "imperial" },
            { label: "Metric", value: "metric" },
        ],
        onChange(value) {
            ui.messagePopover.update(POPOVER_ID, { myUnits: value });
        },
    },
});

interface ConversionRule {
    regex: RegExp;
    convert: (...groups: string[]) => string;
}

const fmt = (n: number) => Number(n.toFixed(2)).toString();

// Matches metric units -> converts to imperial
const METRIC_TO_IMPERIAL: ConversionRule[] = [
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(km\/h|kmph|kph|kilometers?\/h)\b/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 0.621371)} mph`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*°?c(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 9 / 5 + 32)} °F`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:km|kms|kilometers?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 0.621371)} mi`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:cm|centimeters?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) / 2.54)} in`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:m|meters?)(?!\w|\/)/gi,
        convert: (_, v) => {
            const totalFeet = parseFloat(v) * 3.28084;
            const wholeFeet = Math.trunc(totalFeet);
            const remInches = Math.abs(totalFeet - wholeFeet) * 12;
            if (remInches < 0.01) return `${wholeFeet} ft`;
            return `${fmt(totalFeet)} ft (${wholeFeet}'${fmt(remInches)}")`;
        },
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:kg|kilo(?:gram)?s?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 2.20462)} lb`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:grams?|g)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 0.035274)} oz`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:liters?|litres?|l)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 0.264172)} gal`,
    },
];

// Matches imperial units -> converts to metric
const IMPERIAL_TO_METRIC: ConversionRule[] = [
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:mph|m\/h)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 1.60934)} km/h`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*°?f(?!\w)/gi,
        convert: (_, v) => `${fmt((parseFloat(v) - 32) * 5 / 9)} °C`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(\d+)'\s*(\d+(?:\.\d+)?)(?:"|'')?/g,
        convert: (_, ft, inch) => `${fmt(parseFloat(ft) * 0.3048 + parseFloat(inch) * 0.0254)} m`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(\d+)\s*(?:f(?:ee|oo)?t)\s*(\d+(?:\.\d+)?)\s*(?:in(?:ches?)?)(?!\w)/gi,
        convert: (_, ft, inch) => `${fmt(parseFloat(ft) * 0.3048 + parseFloat(inch) * 0.0254)} m`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(\d+(?:\.\d+)?)\s*(?:lbs?|pounds?)\s*(\d+(?:\.\d+)?)\s*(?:ozs?|ounces?)(?!\w)/gi,
        convert: (_, lb, oz) => `${fmt(parseFloat(lb) * 0.453592 + parseFloat(oz) * 0.0283495)} kg`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:mi|miles?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 1.60934)} km`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:f(?:ee|oo)?t)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 0.3048)} m`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:in(?:ches?)?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 2.54)} cm`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:lbs?|pounds?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 0.453592)} kg`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:ozs?|ounces?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 28.3495)} g`,
    },
    {
        regex: /(?<![A-Za-z0-9_])(-?\d+(?:\.\d+)?)\s*(?:gal|gallons?)(?!\w)/gi,
        convert: (_, v) => `${fmt(parseFloat(v) * 3.78541)} L`,
    },
];

function convertText(text: string, overrideTarget?: "imperial" | "metric"): string[] {
    const target = overrideTarget ?? (settings.store.myUnits === "metric" ? "metric" : "imperial");
    const rules = target === "imperial" ? METRIC_TO_IMPERIAL : IMPERIAL_TO_METRIC;
    const occupied: Array<[number, number]> = [];
    const hits: Array<{ index: number; entry: string; }> = [];

    for (const rule of rules) {
        const re = new RegExp(rule.regex.source, rule.regex.flags);
        for (const match of text.matchAll(re)) {
            const start = match.index ?? 0;
            const end = start + match[0].length;
            if (occupied.some(([s, e]) => start < e && end > s)) continue;
            occupied.push([start, end]);
            const converted = rule.convert(...match);
            hits.push({ index: start, entry: `${match[0].trim()} = ${converted}` });
        }
    }

    hits.sort((a, b) => a.index - b.index);
    return hits.map(h => h.entry);
}

function attachConversionAccessory(messageId: string, targetUsed: string, inline: string): void {
    const existing = accessoryDisposers.get(messageId);
    if (existing) {
        existing();
        accessoryDisposers.delete(messageId);
    }
    if (accessoryDisposers.size >= MAX_ACCESSORIES) {
        const oldest = accessoryDisposers.keys().next().value;
        if (oldest !== undefined) {
            accessoryDisposers.get(oldest)?.();
            accessoryDisposers.delete(oldest);
        }
    }
    const dispose = ui.messageAccessories.add(
        `unit-converter-${messageId}`,
        {
            icon: "icons/ArrowsLeftRight.svg",
            label: `Converted (→ ${targetUsed})`,
            text: inline,
            tooltip: "Click to dismiss conversion",
            onClick() {
                dispose();
                accessoryDisposers.delete(messageId);
            },
        },
        messageId,
    );
    accessoryDisposers.set(messageId, dispose);
}

let removePopover: (() => void) | null = null;

definePlugin({
    name: "UnitConverter",
    description: "Converts metric units to Imperal units and vice versa",
    tags: ["Utility"],
    authors: [{ name: "sadan", id: "521819891141967883" }],
    settings,

    start() {
        running = true;
        removePopover = ui.messagePopover.add(POPOVER_ID, {
            icon: "icons/ArrowsLeftRight.svg",
            tooltip: "Convert Units",
            label: "Convert Units",
            myUnits: settings.store.myUnits,
            async onClick(event) {
                const msg = await getContextMessage(event);
                if (!running) return;
                const text = String(msg?.content || "").trim();
                if (!text) {
                    native.showToast?.("UnitConverter: no message text to convert.", "warning");
                    return;
                }
                const preferred = settings.store.myUnits === "metric" ? "metric" : "imperial";
                const fallback = preferred === "metric" ? "imperial" : "metric";
                let conversions = convertText(text, preferred);
                let targetUsed: "imperial" | "metric" = preferred;
                if (conversions.length === 0) {
                    conversions = convertText(text, fallback);
                    targetUsed = fallback;
                }
                if (conversions.length === 0) {
                    native.showToast?.("UnitConverter: no convertible units found in message.", "info");
                    return;
                }
                const inline = conversions.join(" | ");
                if (event.messageId) {
                    attachConversionAccessory(event.messageId, targetUsed, inline);
                }
                native.copyToClipboard?.(inline);
                ui.modals.alert(
                    `Unit Conversions (→ ${targetUsed})`,
                    `${conversions.map(c => `• ${c}`).join("\n")}\n\nCopied to clipboard.`,
                );
                native.showToast?.(inline, "success");
            },
        });
    },

    stop() {
        running = false;
        removePopover?.();
        removePopover = null;
        for (const dispose of accessoryDisposers.values()) {
            dispose();
        }
        accessoryDisposers.clear();
    },

    gateway: {
        MESSAGE_DELETE(data: Record<string, any>) {
            const id = typeof data?.id === "string" ? data.id : "";
            if (!id) return;
            const dispose = accessoryDisposers.get(id);
            if (dispose) {
                dispose();
                accessoryDisposers.delete(id);
            }
        },
        MESSAGE_DELETE_BULK(data: Record<string, any>) {
            if (!Array.isArray(data?.ids)) return;
            for (const id of data.ids) {
                const key = String(id);
                const dispose = accessoryDisposers.get(key);
                if (dispose) {
                    dispose();
                    accessoryDisposers.delete(key);
                }
            }
        },
    },

    commands: [
        {
            name: "convert",
            description: "Convert metric/imperial measurements in text",
            usage: "/convert <value unit>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /convert <e.g. 100km or 72F or 5'10\">");
                    return { cancel: true };
                }
                const preferred = settings.store.myUnits === "metric" ? "metric" : "imperial";
                const fallback = preferred === "metric" ? "imperial" : "metric";
                let conversions = convertText(raw, preferred);
                if (conversions.length === 0) {
                    conversions = convertText(raw, fallback);
                }
                if (conversions.length === 0) {
                    messages.sendBotMessage(ctx.channelId, `No convertible units found in "${raw}".`);
                    return { cancel: true };
                }
                const out = conversions.join(" | ");
                native.copyToClipboard?.(out);
                messages.sendBotMessage(ctx.channelId, out);
                return { cancel: true };
            },
        },
    ],
});
