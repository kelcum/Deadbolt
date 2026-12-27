import { decode } from "@api/Images";
import { draw, type OverlayItem, viewport } from "@api/Overlay";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const CAT_URL = "https://raw.githubusercontent.com/adryd325/oneko.js/5281d057c4ea9bd4f6f997ee96ba30491aed16c0/oneko.gif";

function normalizeHex(raw: string, fallback: string): string {
    const trimmed = raw.trim();
    if (/^#[0-9a-f]{6}$/i.test(trimmed)) return trimmed.toUpperCase();
    if (/^[0-9a-f]{6}$/i.test(trimmed)) return `#${trimmed.toUpperCase()}`;
    return fallback;
}

const settings = definePluginSettings({
    buddy: {
        description: "Pick a cursor buddy",
        type: OptionType.SELECT,
        options: [
            { label: "Oneko", value: "oneko", default: true },
            { label: "Fatass Horse", value: "fathorse" },
        ],
    },
    speed: {
        description: "Speed of your buddy",
        type: OptionType.NUMBER,
        default: 10,
        isValid: (value: number) => value >= 0 || "Speed must be bigger than 0",
    },
    fps: {
        description: "Framerate of your buddy",
        type: OptionType.NUMBER,
        default: 24,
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
            }
            if (action === "set-outline" && typeof value === "string") {
                settings.store.outlineColor = normalizeHex(value, "#000000");
            }
        },
    },
    furColor: {
        description: "Fur hex color for Oneko",
        type: OptionType.STRING,
        default: "#FFFFFF",
        hidden: true,
        disabled() { return this.store.buddy !== "oneko"; },
    },
    outlineColor: {
        description: "Outline hex color for Oneko",
        type: OptionType.STRING,
        default: "#000000",
        hidden: true,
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
        isValid: (value: number) => value > 0 || "Size must be bigger than 0",
        disabled() { return this.store.buddy !== "fathorse"; },
    },
    fade: {
        description: "If the horse should fade when the cursor is near",
        type: OptionType.BOOLEAN,
        default: true,
        disabled() { return this.store.buddy !== "fathorse"; },
    },
    freeroam: {
        description: "If the horse should roam freely when idle",
        type: OptionType.BOOLEAN,
        default: true,
        disabled() { return this.store.buddy !== "fathorse"; },
    },
    shake: {
        hidden: true,
        description: "If the horse should shake the window when it's walking",
        type: OptionType.BOOLEAN,
        default: false,
        disabled() { return this.store.buddy !== "fathorse"; },
    },
});

migratePluginSettings("CursorBuddy", "Oneko", "oneko");

definePlugin({
    name: "CursorBuddy",
    description: "Adds a sprite that follows your cursor.",
    tags: ["Appearance", "Customisation", "Fun"],
    searchTerms: ["Oneko", "FatassHorse", "Pet"],
    authors: [Devs.Ven, Devs.adryd, EquicordDevs.nexpid, EquicordDevs.ZcraftElite],
    isModified: true,
    settings,
    start() {
        const cat = [
            [[3, 0], [3, 1]], [[5, 1], [5, 2]], [[6, 3], [7, 2]], [[5, 3], [6, 1]],
            [[4, 2], [4, 3]], [[1, 0], [1, 1]], [[1, 2], [1, 3]], [[0, 2], [0, 3]],
        ];
        let x = settings.store.buddy === "fathorse" ? Math.min(settings.store.size, 512) / 2 : 16;
        let y = x, targetX = 0, targetY = 0;
        let mouseX = -1, mouseY = -1, lastMove = 0, nextMove = 0, frame = 0;
        let last = 0, idle = 0, resting = 0;
        let pose: number[][] = [];
        let sheet: Uint8Array | undefined;
        let loading = false, previous = "";
        const frames = new Map<number, { x: number; y: number; fur: boolean; }[]>();
        setInterval(() => {
            const now = Date.now();
            if (now - last < 1000 / settings.store.fps) return;
            const view = viewport();
            if (!view) return;
            last = now;
            const horse = settings.store.buddy === "fathorse";
            const size = horse ? Math.min(settings.store.size, 512) : 32;
            if (mouseX !== view.x || mouseY !== view.y || !horse || !settings.store.freeroam) {
                targetX = mouseX = view.x;
                targetY = mouseY = view.y;
                lastMove = now;
                nextMove = now + 9000;
            }
            const roaming = now - lastMove >= 9000;
            if (roaming && now >= nextMove) {
                const angle = Math.random() * 2 * Math.PI;
                const stride = Math.min(view.width, view.height) * 50 / size;
                targetX = Math.abs((targetX + Math.sin(angle) * stride) % view.width);
                targetY = Math.abs((targetY + Math.cos(angle) * stride) % view.height);
                nextMove = now + 3000;
            }
            const dx = targetX - x, dy = targetY - y;
            const distance = Math.hypot(dx, dy);
            const speed = roaming ? Math.min(settings.store.speed, 12) : settings.store.speed;
            const moving = distance >= Math.max(speed, horse ? size * 0.7 : 48);
            if (moving && roaming) nextMove = now + 3000;
            const alert = !horse && moving && idle > 1;
            if (moving || horse) {
                idle = alert ? Math.min(idle, 7) - 1 : 0;
                pose = [];
            } else if (++idle > 10 && !pose.length && Math.random() < 0.005) {
                const poses = [[[2, 0], [2, 1]], [[5, 0], [6, 0], [7, 0]]];
                if (x < 32) poses.push([[4, 0], [4, 1]]);
                if (y < 32) poses.push([[0, 0], [0, 1]]);
                if (x > view.width - 32) poses.push([[2, 2], [2, 3]]);
                if (y > view.height - 32) poses.push([[7, 1], [6, 2]]);
                pose = poses[Math.floor(Math.random() * poses.length)];
                resting = 0;
            }
            const horizontal = Math.abs(dx) > distance / 2 ? Math.sign(dx) : 0;
            const vertical = Math.abs(dy) > distance / 2 ? Math.sign(dy) : 0;
            const direction = distance ? (Math.round(Math.atan2(vertical, horizontal) * 4 / Math.PI) + 8) % 8 : 2;
            frame = moving ? frame + 1 : 0;
            if (moving && !alert && (!horse || frame % 2 || distance > Math.hypot(view.width, view.height) / 2)) {
                x += dx * speed / distance;
                y += dy * speed / distance;
            }
            x = Math.max(size / 2, Math.min(view.width - size / 2, x));
            y = Math.max(size / 2, Math.min(view.height - size / 2, y));
            let [column, row] = alert ? [7, 3] : moving ? cat[direction][frame % 2] : [3, 3];
            if (pose.length) {
                const sleeping = pose[0][0] === 2 && pose[0][1] === 0;
                const step = sleeping ? Math.floor(resting / 4) : resting;
                [column, row] = sleeping && resting < 8 ? [3, 2] : pose[step % pose.length];
                if (++resting > (sleeping ? 192 : 9)) pose = [];
            }

            const fur = settings.store.furColor;
            const outline = settings.store.outlineColor;
            if (!horse && (fur !== "#FFFFFF" || outline !== "#000000")) {
                if (!loading) {
                    loading = true;
                    void fetch(CAT_URL).then(async response => {
                        if (!response.ok) return;
                        const [image] = await decode(await response.bytes());
                        if (image?.width === 256 && image.height === 128) sheet = image.data;
                    }).catch(() => {});
                }
                if (sheet) {
                    const index = row * 8 + column;
                    const state = [index, x, y, fur, outline].join(":");
                    if (state === previous) return;
                    let pixels = frames.get(index);
                    if (!pixels) {
                        pixels = [];
                        for (let i = 0; i < 1024; i++) {
                            const dx = i % 32, dy = Math.floor(i / 32);
                            const offset = ((row * 32 + dy) * 256 + column * 32 + dx) * 4;
                            if (sheet[offset + 3]) pixels.push({ x: dx, y: dy, fur: sheet[offset] === 255 });
                        }
                        frames.set(index, pixels);
                    }
                    if (pixels.length && pixels.length <= 512) {
                        const items: OverlayItem[] = pixels.map(pixel => ({
                            x: Math.round(x) - 16 + pixel.x, y: Math.round(y) - 16 + pixel.y, size: 1,
                            color: pixel.fur ? fur : outline,
                        }));
                        if (draw(items)) {
                            previous = state;
                            return;
                        }
                    }
                }
            }
            previous = "";
            draw([{
                x: x - size / 2, y: y - size / 2, size,
                opacity: roaming ? 0.8 : horse && settings.store.fade ? Math.min(1, 0.15 + 0.85 * distance / (size * 0.6)) : 1,
                sprite: horse ? {
                    url: "https://raw.githubusercontent.com/nexpid/fatass-horse/08bc4042750d5f995c55327f7b6c6710158f5263/sheet.png",
                    columns: 9, rows: 8, column: frame % 9, row: direction,
                } : {
                    url: CAT_URL,
                    columns: 8, rows: 4, column, row,
                },
            }]);
        }, 16);
    },
});
