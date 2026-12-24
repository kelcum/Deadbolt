import { definePluginSettings } from "@api/Settings";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const PRESETS = {
    Graphite: { accent: "#5865f2", base: "#202124", panel: "#161719", text: "#e8e9ed" },
    Midnight: { accent: "#8b9dff", base: "#171d2c", panel: "#101521", text: "#e0e8ff" },
    Paper: { accent: "#3559cc", base: "#f5f5f8", panel: "#e6e8ee", text: "#20232c" },
};

const FONTS = [
    { label: "Discord default", value: "default" },
    { label: "System", value: "system" },
    { label: "Monospace", value: "mono" },
];
const FAMILIES: Record<string, string> = { system: "Segoe UI", mono: "Consolas" };

type Palette = typeof PRESETS.Graphite & { font?: string; };

const KEYS = ["accent", "base", "panel", "text"] as const;
const STYLE_ID = "theme-designer";
const HEX = /^#[0-9a-f]{6}$/i;

let modal: Equicord.CustomModalHandle | undefined;

const settings = definePluginSettings({
    palette: { type: OptionType.CUSTOM, description: "Theme palette", default: PRESETS.Graphite, hidden: true },
    apply: { type: OptionType.BOOLEAN, default: false, description: "Use the saved visual palette", onChange: refresh },
});

function validated(palette: Palette) {
    return { ...Object.fromEntries(KEYS.map(key => [key, HEX.test(palette[key]) ? palette[key] : PRESETS.Graphite[key]])), font: palette.font } as Palette;
}

function refresh() {
    if (!settings.store.apply) return void unregisterStyle(STYLE_ID);
    const p = validated(settings.store.palette);
    const family = FAMILIES[p.font ?? ""];
    const font = family ? `@font-face { font-family: "gg sans"; src: local("${family}"); } ` : "";
    registerStyle(STYLE_ID, `${font}:root, .theme-dark, .theme-light { --background-primary: ${p.base}; --background-secondary: ${p.panel}; --background-tertiary: ${p.panel}; --background-base-lowest: ${p.panel}; --background-base-lower: ${p.panel}; --background-base-low: ${p.base}; --background-surface-high: ${p.base}; --text-normal: ${p.text}; --text-default: ${p.text}; --text-strong: ${p.text}; --header-primary: ${p.text}; --brand-500: ${p.accent}; --brand-560: ${p.accent}; }`);
}

function luminance(hex: string) {
    const [r, g, b] = [1, 3, 5].map(at => {
        const c = parseInt(hex.slice(at, at + 2), 16) / 255;
        return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string) {
    const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
    return (high + 0.05) / (low + 0.05);
}

function openDesigner() {
    let palette: Palette = validated(settings.store.palette);

    const body = (): Equicord.UiNode => {
        const shown = validated(palette);
        const valid = KEYS.every(key => HEX.test(palette[key]));
        const ratio = Math.min(contrast(shown.text, shown.base), contrast(shown.text, shown.panel));
        return {
            type: "stack",
            gap: 10,
            children: [
                { type: "text", text: "Adjust the palette without writing CSS. Preview the colors below, then apply. Other themes may override these variables." },
                { type: "row", gap: 8, children: Object.keys(PRESETS).map(name => ({ type: "button", id: name, label: name, action: `preset:${name}`, size: "small", variant: "secondary" })) },
                ...KEYS.map((key): Equicord.UiNode => ({
                    type: "row",
                    gap: 8,
                    align: "center",
                    children: [{ type: "text", text: key, width: 60 }, { type: "color", id: key, value: palette[key], action: key }],
                })),
                {
                    type: "row",
                    gap: 8,
                    align: "center",
                    children: [{ type: "text", text: "Font", width: 60 }, { type: "select", id: "font", value: palette.font ?? "default", options: FONTS, action: "font" }],
                },
                {
                    type: "stack",
                    gap: 12,
                    padding: 14,
                    radius: 8,
                    background: shown.base,
                    children: [
                        { type: "stack", padding: 10, radius: 6, background: shown.panel, children: [{ type: "text", text: "Example channel · Preview", color: shown.text }] },
                        { type: "text", text: "This is how a message might appear.", color: shown.text },
                        { type: "row", children: [{ type: "badge", text: "Accent color", color: "#ffffff", bg: shown.accent }] },
                    ],
                },
                { type: "text", text: `Text contrast: ${ratio.toFixed(1)}:1${ratio < 4.5 ? " · Increase contrast to apply." : ""}`, size: 12, color: ratio < 4.5 ? "danger" : "muted" },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "button", id: "apply", label: "Apply palette", action: "apply", variant: "primary", disabled: !valid || ratio < 4.5 },
                        { type: "button", id: "restore", label: "Restore normal theme", action: "restore", variant: "secondary", disabled: !settings.store.apply },
                    ],
                },
            ],
        };
    };

    const handle = openModal({
        title: "Theme designer",
        size: "md",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "secondary" }],
        onAction(action, value = "") {
            if (action === "close") return void handle.close();
            if (action.startsWith("preset:")) palette = PRESETS[action.slice(7) as keyof typeof PRESETS];
            else if (action === "apply") {
                if (!KEYS.every(key => HEX.test(palette[key])) || Math.min(contrast(palette.text, palette.base), contrast(palette.text, palette.panel)) < 4.5) return;
                settings.store.palette = palette;
                settings.store.apply = true;
                refresh();
            } else if (action === "restore") {
                settings.store.apply = false;
                refresh();
            } else palette = { ...palette, [action]: value };
            handle.update({ body: body() });
        },
    });
    modal = handle;
}

definePlugin({
    name: "ThemeDesigner",
    description: "Build and apply a local color palette with a visual preview and restore option.",
    authors: [DeadboltDevs.Zot],
    tags: ["Appearance", "Customisation"],
    settings,
    start: refresh,
    stop() {
        unregisterStyle(STYLE_ID);
        modal?.close();
        modal = undefined;
    },
    toolboxActions: { "Theme designer": openDesigner },
    settingsAboutComponent: () => ({ type: "button", id: "open", label: "Open theme designer", action: "open" }),
    onAboutAction: openDesigner,
});
