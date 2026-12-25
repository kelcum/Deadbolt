import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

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
        onChange: () => refreshMessageAccessories(),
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
        onChange: () => refreshMessageAccessories(),
    },
    blockView: {
        type: OptionType.SELECT,
        description: "Where to display colored block",
        default: BlockDisplayType.RIGHT,
        onChange: () => refreshMessageAccessories(),
        options: [
            { label: "Right side", value: BlockDisplayType.RIGHT, default: true },
            { label: "Left side", value: BlockDisplayType.LEFT },
            { label: "Both sides", value: BlockDisplayType.BOTH },
        ],
        disabled: (): boolean => settings.store.renderType !== RenderType.BLOCK,
    },
});

definePlugin({
    name: "MessageColors",
    description: "Displays color codes like #FF0042 inside of messages",
    tags: ["Appearance", "Chat"],
    authors: [EquicordDevs.Hen],
    settings,

    start() {
        addMessageAccessory("MessageColors", ({ message }) => {
            const text = message.content;
            if (typeof text !== "string" || text.includes("||") || !/#|rgba?\(|hsl\(/i.test(text)) return null;
            const plain = text.replace(/\x60{3}[\s\S]*?(?:\x60{3}|$)|\x60[^\x60\n]*\x60|https?:\/\/\S+|\[[^\]\n]*\]\([^)]+\)/gi, " ");
            const colors = /#(?:[0-9a-f]{6}|[0-9a-f]{3})\b|\b(rgb|rgba|hsl)\(([^()\n]{1,64})\)/gi;
            const children: Equicord.UiNode[] = [];
            for (const match of plain.matchAll(colors)) {
                const [label, fn, args] = match;
                if (plain[match.index - 1] === "\\") continue;
                let rgb: number[];
                let hslLightness: number | undefined;
                if (!fn) {
                    if (label.length === 4 && !settings.store.enableShortHexCodes) continue;
                    const hex = label.length === 4 ? label.slice(1).replace(/./g, "$&$&") : label.slice(1);
                    rgb = [0, 2, 4].map(offset => parseInt(hex.slice(offset, offset + 2), 16));
                } else {
                    const parts = args.trim().split(/\s*[,/]\s*|\s+/);
                    const kind = fn.toLowerCase();
                    if (parts.length !== (kind === "rgba" ? 4 : 3)) continue;
                    if (kind === "hsl") {
                        if (!/^\d{1,3}°?$/.test(parts[0]) || !parts.slice(1).every(p => /^\d{1,3}%?$/.test(p))) continue;
                        const [hue, saturation, lightness] = parts.map(p => parseInt(p, 10));
                        if (saturation > 100 || lightness > 100) continue;
                        const light = lightness / 100;
                        hslLightness = light * 255;
                        const chroma = saturation / 100 * Math.min(light, 1 - light);
                        rgb = [0, 8, 4].map(offset => {
                            const k = (offset + hue / 30) % 12;
                            return Math.round(255 * (light - chroma * Math.max(-1, Math.min(k - 3, 9 - k, 1))));
                        });
                    } else {
                        if (!parts.slice(0, 3).every(p => /^\d{1,3}$/.test(p) && +p <= 255)) continue;
                        rgb = parts.slice(0, 3).map(Number);
                        if (kind === "rgba") {
                            const alpha = parts[3];
                            if (!/^\d*\.?\d+$/.test(alpha) || +alpha > 1) continue;
                            rgb.push(Math.round(+alpha * 255));
                        }
                    }
                }
                const color = "#" + rgb.map(channel => channel.toString(16).padStart(2, "0")).join("");
                const { renderType, blockView } = settings.store;
                if (renderType === RenderType.BACKGROUND) {
                    const light = (hslLightness ?? (rgb[0] * 2126 + rgb[1] * 7152 + rgb[2] * 722) / 10000) >= 115;
                    children.push({ type: "badge", text: label, bg: color, color: light ? "#000000" : "#ffffff" });
                } else if (renderType === RenderType.BLOCK) {
                    const block: Equicord.UiNode = { type: "text", text: "■", size: 16, color };
                    const row: Equicord.UiNode[] = [{ type: "text", text: label, size: 13 }];
                    if (blockView !== BlockDisplayType.RIGHT) row.unshift(block);
                    if (blockView !== BlockDisplayType.LEFT) row.push(block);
                    children.push({ type: "row", gap: 2, children: row });
                } else {
                    children.push({ type: "text", text: label, color, size: 13 });
                }
                if (children.length >= 24) break;
            }
            return children.length ? { type: "row", gap: 8, wrap: true, children } : null;
        });
    },

    stop() {
        removeMessageAccessory("MessageColors");
    },
});
