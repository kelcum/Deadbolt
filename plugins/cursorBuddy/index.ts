const { OptionType, definePlugin, definePluginSettings, styles } = equicord;

const ONEKO_IMAGE = "https://raw.githubusercontent.com/adryd325/oneko.js/5281d057c4ea9bd4f6f997ee96ba30491aed16c0/oneko.gif";
const FATASS_HORSE_IMAGE = "https://raw.githubusercontent.com/nexpid/fatass-horse/08bc4042750d5f995c55327f7b6c6710158f5263/sheet.png";

let running = false;
let removeStyle: (() => void) | null = null;

function normalizeHex(raw: string, fallback: string): string {
    const trimmed = raw.trim();
    if (/^#[0-9a-f]{6}$/i.test(trimmed)) return trimmed.toUpperCase();
    if (/^[0-9a-f]{6}$/i.test(trimmed)) return `#${trimmed.toUpperCase()}`;
    return fallback;
}

function buildBuddyCss(): string {
    const s = settings.store;
    const sprite = s.buddy === "fathorse" ? FATASS_HORSE_IMAGE : ONEKO_IMAGE;
    const fur = normalizeHex(s.furColor || "#FFFFFF", "#FFFFFF");
    const outline = normalizeHex(s.outlineColor || "#000000", "#000000");
    const size = Number.isFinite(s.size) && s.size > 0 ? Math.round(s.size) : 120;
    const fps = Number.isFinite(s.fps) && s.fps > 0 ? Math.round(s.fps) : 24;
    const speed = Number.isFinite(s.speed) && s.speed >= 0 ? s.speed : 10;

    return [
        `:root {`,
        `  --vc-cursor-buddy-kind: "${s.buddy}";`,
        `  --vc-cursor-buddy-sprite: url("${sprite}");`,
        `  --vc-cursor-buddy-speed: ${speed};`,
        `  --vc-cursor-buddy-fps: ${fps};`,
        `  --vc-cursor-buddy-fur-color: ${fur};`,
        `  --vc-cursor-buddy-outline-color: ${outline};`,
        `  --vc-cursor-buddy-size: ${size}px;`,
        `  --vc-cursor-buddy-fade: ${s.fade ? 1 : 0};`,
        `  --vc-cursor-buddy-freeroam: ${s.freeroam ? 1 : 0};`,
        `  --vc-cursor-buddy-shake: ${s.shake ? 1 : 0};`,
        `}`,
    ].join("\n");
}

function reloadBuddy(): void {
    if (!running) return;
    removeStyle?.();
    removeStyle = styles.register("cursor-buddy", buildBuddyCss());
}

const settings = definePluginSettings({
    buddy: {
        description: "Pick a cursor buddy",
        type: OptionType.SELECT,
        options: [
            { label: "Oneko", value: "oneko", default: true },
            { label: "Fatass Horse", value: "fathorse" },
        ],
        onChange: reloadBuddy,
    },
    speed: {
        description: "Speed of your buddy",
        type: OptionType.NUMBER,
        default: 10,
        onChange: () => reloadBuddy(),
        isValid: (value: number) => value >= 0 || "Speed must be bigger than 0",
    },
    fps: {
        description: "Framerate of your buddy",
        type: OptionType.NUMBER,
        default: 24,
        onChange: () => reloadBuddy(),
        isValid: (value: number) => value > 0 || "Framerate must be bigger than 0",
    },
    onekoSection: {
        type: OptionType.COMPONENT,
        description: "Oneko settings section",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Oneko" },
                    { type: "divider" },
                ],
            };
        },
    },
    onekoColorSettings: {
        type: OptionType.COMPONENT,
        description: "Oneko fur and outline colors",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "row",
                        gap: 12,
                        children: [
                            { type: "text", text: "Fur Color", size: 13, weight: 600, color: "muted", width: 120 },
                            {
                                type: "input",
                                id: "oneko-fur",
                                value: settings.store.furColor,
                                placeholder: "#FFFFFF",
                                action: "set-fur",
                            },
                        ],
                    },
                    {
                        type: "row",
                        gap: 12,
                        children: [
                            { type: "text", text: "Outline Color", size: 13, weight: 600, color: "muted", width: 120 },
                            {
                                type: "input",
                                id: "oneko-outline",
                                value: settings.store.outlineColor,
                                placeholder: "#000000",
                                action: "set-outline",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-fur" && typeof value === "string") {
                settings.store.furColor = normalizeHex(value, "#FFFFFF");
                reloadBuddy();
            }
            if (action === "set-outline" && typeof value === "string") {
                settings.store.outlineColor = normalizeHex(value, "#000000");
                reloadBuddy();
            }
        },
    },
    furColor: {
        description: "Fur hex color for Oneko",
        type: OptionType.STRING,
        default: "#FFFFFF",
        hidden: true,
        onChange: reloadBuddy,
        disabled() { return this.store.buddy !== "oneko"; },
    },
    outlineColor: {
        description: "Outline hex color for Oneko",
        type: OptionType.STRING,
        default: "#000000",
        hidden: true,
        onChange: reloadBuddy,
        disabled() { return this.store.buddy !== "oneko"; },
    },
    fathorseSection: {
        type: OptionType.COMPONENT,
        description: "Fatass Horse settings section",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Fatass Horse" },
                    { type: "divider" },
                ],
            };
        },
    },
    size: {
        description: "Size of the fatass horse",
        type: OptionType.NUMBER,
        default: 120,
        onChange: () => reloadBuddy(),
        isValid: (value: number) => value > 0 || "Size must be bigger than 0",
        disabled() { return this.store.buddy !== "fathorse"; },
    },
    fade: {
        description: "If the horse should fade when the cursor is near",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: reloadBuddy,
        disabled() { return this.store.buddy !== "fathorse"; },
    },
    freeroam: {
        description: "If the horse should roam freely when idle",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: reloadBuddy,
        disabled() { return this.store.buddy !== "fathorse"; },
    },
    shake: {
        description: "If the horse should shake the window when it's walking",
        type: OptionType.BOOLEAN,
        default: false,
        onChange: reloadBuddy,
        disabled() { return this.store.buddy !== "fathorse"; },
    },
});

definePlugin({
    name: "CursorBuddy",
    description: "Adds a sprite that follows your cursor.",
    tags: ["Appearance", "Customisation", "Fun"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "adryd", id: "0" },
        { name: "Nexpid", id: "853550207039832084" },
        { name: "ZcraftElite", id: "926788037785047050" },
    ],
    settings,

    start() {
        running = true;
        reloadBuddy();
    },

    stop() {
        running = false;
        removeStyle?.();
        removeStyle = null;
    },
});
