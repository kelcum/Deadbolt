import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native, styles } = equicord;

const STYLE_ID = "message-colors";
const STYLE_CSS = `
.vc-color-block {
    aspect-ratio: 1/1;
    background: var(--color);
    height: 1rem;
    vertical-align: middle;
    margin-bottom: 0.2rem;
    border-radius: 4px;
    display: inline-block;
    user-select: none;
    box-sizing: border-box;
}
.vc-color-bg {
    background: var(--color);
}
.theme-dark .vc-color-bg.vc-color-bg-invert,
.theme-light .vc-color-bg:not(.vc-color-bg-invert) {
    color: var(--background-secondary-alt);
}
`;

let removeStyle: (() => void) | null = null;

const RenderType = {
    BLOCK: 0,
    FOREGROUND: 1,
    BACKGROUND: 2,
} as const;

const BlockDisplayType = {
    LEFT: 0,
    RIGHT: 1,
    BOTH: 2,
} as const;

const settings = definePluginSettings({
    renderType: {
        type: OptionType.SELECT,
        description: "How to render colors",
        default: RenderType.FOREGROUND,
        options: [
            { label: "Text color", value: RenderType.FOREGROUND, default: true },
            { label: "Block nearby", value: RenderType.BLOCK },
            { label: "Background color", value: RenderType.BACKGROUND },
        ],
    },
    enableShortHexCodes: {
        type: OptionType.BOOLEAN,
        description: "Enable 3 char hex-code like #39f",
        default: true,
        restartNeeded: true,
    },
    blockView: {
        type: OptionType.SELECT,
        description: "Where to display colored block",
        default: BlockDisplayType.RIGHT,
        options: [
            { label: "Right side", value: BlockDisplayType.RIGHT, default: true },
            { label: "Left side", value: BlockDisplayType.LEFT },
            { label: "Both sides", value: BlockDisplayType.BOTH },
        ],
    },
});

const RGB_RE = /rgb\(\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*\)/gi;
const RGBA_RE = /rgba\(\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*(?:,|\s|\/)\s*([+-]?(?:\d*\.)?\d+%?)\s*\)/gi;
const HSL_RE = /hsl\(\s*(\d{1,3})°?\s*(?:,|\s)\s*(\d{1,3})%?\s*(?:,|\s)\s*(\d{1,3})%?\s*\)/gi;

function clampByte(n: number): number {
    return Math.max(0, Math.min(255, Math.round(n)));
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
    const rn = r / 255;
    const gn = g / 255;
    const bn = b / 255;
    const max = Math.max(rn, gn, bn);
    const min = Math.min(rn, gn, bn);
    const l = (max + min) / 2;
    let h = 0;
    let s = 0;
    if (max !== min) {
        const d = max - min;
        s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
        if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
        else if (max === gn) h = (bn - rn) / d + 2;
        else h = (rn - gn) / d + 4;
        h /= 6;
    }
    return [Math.round(h * 360), Math.round(s * 100), Math.round(l * 100)];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
    const hn = ((h % 360) + 360) % 360 / 360;
    const sn = Math.max(0, Math.min(100, s)) / 100;
    const ln = Math.max(0, Math.min(100, l)) / 100;
    if (sn === 0) {
        const v = clampByte(ln * 255);
        return [v, v, v];
    }
    const q = ln < 0.5 ? ln * (1 + sn) : ln + sn - ln * sn;
    const p = 2 * ln - q;
    const hue2rgb = (t: number) => {
        let x = t;
        if (x < 0) x += 1;
        if (x > 1) x -= 1;
        if (x < 1 / 6) return p + (q - p) * 6 * x;
        if (x < 1 / 2) return q;
        if (x < 2 / 3) return p + (q - p) * (2 / 3 - x) * 6;
        return p;
    };
    return [
        clampByte(hue2rgb(hn + 1 / 3) * 255),
        clampByte(hue2rgb(hn) * 255),
        clampByte(hue2rgb(hn - 1 / 3) * 255),
    ];
}

function parseColor(raw: string): { r: number; g: number; b: number; alpha?: string } | null {
    const trimmed = raw.trim();

    if (trimmed.startsWith("#")) {
        let hex = trimmed.slice(1);
        if (hex.length === 3 && settings.store.enableShortHexCodes) {
            hex = hex.split("").map(c => c + c).join("");
        }
        if (!/^[0-9a-fA-F]{6}$/.test(hex)) return null;
        return {
            r: parseInt(hex.slice(0, 2), 16),
            g: parseInt(hex.slice(2, 4), 16),
            b: parseInt(hex.slice(4, 6), 16),
        };
    }

    const rgba = /^rgba\(\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*(?:,|\s|\/)\s*([+-]?(?:\d*\.)?\d+%?)\s*\)$/i.exec(trimmed);
    if (rgba) {
        return {
            r: clampByte(Number(rgba[1])),
            g: clampByte(Number(rgba[2])),
            b: clampByte(Number(rgba[3])),
            alpha: rgba[4],
        };
    }

    const rgb = /^rgb\(\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*(?:,|\s)\s*(\d{1,3})\s*\)$/i.exec(trimmed);
    if (rgb) {
        return {
            r: clampByte(Number(rgb[1])),
            g: clampByte(Number(rgb[2])),
            b: clampByte(Number(rgb[3])),
        };
    }

    const hsl = /^hsl\(\s*(\d{1,3})°?\s*(?:,|\s)\s*(\d{1,3})%?\s*(?:,|\s)\s*(\d{1,3})%?\s*\)$/i.exec(trimmed);
    if (hsl) {
        const [r, g, b] = hslToRgb(Number(hsl[1]), Number(hsl[2]), Number(hsl[3]));
        return { r, g, b };
    }

    return null;
}

function formatColorSummary(raw: string): string | null {
    const parsed = parseColor(raw);
    if (!parsed) return null;
    const { r, g, b, alpha } = parsed;
    const [h, s, l] = rgbToHsl(r, g, b);
    const hex = `#${[r, g, b].map(v => v.toString(16).padStart(2, "0")).join("")}`;
    const lightness = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    const tone = lightness < 115 ? "dark" : "light";
    const rgbStr = alpha !== undefined ? `rgba(${r}, ${g}, ${b}, ${alpha})` : `rgb(${r}, ${g}, ${b})`;
    return `${hex} | ${rgbStr} | hsl(${h}, ${s}%, ${l}%) (${tone})`;
}

function extractColorCodes(content: string): string[] {
    const found: string[] = [];
    const hexRe = settings.store.enableShortHexCodes
        ? /#(?:[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b/g
        : /#[0-9a-fA-F]{6}\b/g;

    for (const re of [hexRe, RGBA_RE, RGB_RE, HSL_RE]) {
        re.lastIndex = 0;
        let m: RegExpExecArray | null;
        while ((m = re.exec(content)) !== null) {
            found.push(m[0]);
        }
    }
    return [...new Set(found)];
}

definePlugin({
    name: "MessageColors",
    description: "Displays color codes like #FF0042 inside of messages",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Hen", id: "279266228151779329" }],
    settings,

    start() {
        removeStyle = styles.register(STYLE_ID, STYLE_CSS);
    },

    stop() {
        removeStyle?.();
        removeStyle = null;
    },

    commands: [
        {
            name: "color",
            description: "Inspect and convert a hex, rgb, rgba, or hsl color code",
            usage: "/color <#hex | rgb(...) | rgba(...) | hsl(...)>",
            execute(ctx) {
                const summary = formatColorSummary(ctx.rawArgs);
                if (!summary) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /color <#rrggbb | #rgb | rgb(...) | rgba(...) | hsl(...)>");
                    return { cancel: true };
                }
                native.copyToClipboard?.(summary);
                messages.sendBotMessage(ctx.channelId, summary);
                return { cancel: true };
            },
        },
    ],
});
