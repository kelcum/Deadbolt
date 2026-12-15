import { dataStore } from "@api/DataStore";
import { native } from "@api/Native";
import { definePluginSettings } from "@api/Settings";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const DATASTORE_KEY = "equicord-customcolors";
const LEGACY_STORE_KEY = "CustomUserColors_colors";

let colors: Record<string, string> = {};
let active = false;
const cleanups: (() => void)[] = [];

function normalizeHex(raw: string): string | null {
    const cleaned = raw.trim().replace(/^#/, "").toLowerCase();
    if (/^[0-9a-f]{6}$/.test(cleaned)) return cleaned;
    if (/^[0-9a-f]{3}$/.test(cleaned)) {
        return cleaned.split("").map(c => c + c).join("");
    }
    return null;
}

function getCustomColorString(id: string | undefined, withHash = true): string | undefined {
    if (!id) return undefined;
    const raw = colors[id];
    if (!raw) return undefined;
    const hex = normalizeHex(raw);
    if (!hex) return undefined;
    return withHash ? `#${hex}` : hex;
}

function persistColors(): void {
    void dataStore.set(DATASTORE_KEY, colors);
}

const DEFAULT_PICKER_HEX = "05afff";

function editColor(id: string, name: string): void {
    const current = getCustomColorString(id, true);
    const raw = (native.readClipboard?.() ?? "").trim();
    const hex = normalizeHex(raw);
    if (!hex && !current) {
        ui.modals.confirm({
            title: `Custom Color — ${name}`,
            body: `No #RRGGBB hex color found in clipboard.\nApply default color #${DEFAULT_PICKER_HEX}, or copy a #RRGGBB color first and click Set Color again.`,
            confirmText: `Save #${DEFAULT_PICKER_HEX}`,
            onConfirm() {
                colors[id] = DEFAULT_PICKER_HEX;
                persistColors();
                native.showToast?.(`Set custom color for ${name} to #${DEFAULT_PICKER_HEX}`);
            },
        });
        return;
    }
    ui.modals.confirm({
        title: `Custom Color — ${name}`,
        body: hex ? `Set the color to #${hex}?` : `Clear the current color (${current})?`,
        confirmText: hex ? "Save" : "Delete Entry",
        onConfirm() {
            if (hex) colors[id] = hex;
            else delete colors[id];
            persistColors();
            native.showToast?.(hex ? `Set custom color for ${name} to #${hex}` : `Cleared custom color for ${name}`);
        },
    });
}

const settings = definePluginSettings({
    dmList: {
        type: OptionType.BOOLEAN,
        description: "Users with custom colors defined will have their name in the dm list colored",
        default: true,
    },
    colorInServers: {
        type: OptionType.BOOLEAN,
        description: "If name colors should be changed within servers",
        default: true,
    },
});

definePlugin({
    name: "CustomUserColors",
    description: "Lets you add a custom color to any user, anywhere! Highly recommend to use with typingTweaks and roleColorEverywhere",
    tags: ["Appearance", "Customisation", "Chat"],
    authors: [EquicordDevs.mochienya],
    settings,

    async start() {
        active = true;
        const saved = await dataStore.get<Record<string, string>>(DATASTORE_KEY);
        if (!active) return;

        if (saved && typeof saved === "object" && Object.keys(saved).length > 0) {
            colors = {};
            for (const [k, v] of Object.entries(saved)) {
                if (typeof v === "string") {
                    const hex = normalizeHex(v);
                    if (hex) colors[k] = hex;
                }
            }
        } else {
            const legacy = await dataStore.get<Record<string, string>>(LEGACY_STORE_KEY);
            if (!active) return;
            colors = {};
            if (legacy && typeof legacy === "object") {
                for (const [k, v] of Object.entries(legacy)) {
                    if (typeof v === "string") {
                        const hex = normalizeHex(v);
                        if (hex) colors[k] = hex;
                    }
                }
                if (Object.keys(colors).length > 0) persistColors();
            }
        }

        while (cleanups.length) cleanups.pop()?.();
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/EyeDropper.svg",
                id: "set-color",
                label: "Set Color",
                onClick(event) {
                    const id = event.userId;
                    if (!id) return;
                    const user = stores.user(id);
                    editColor(id, user?.global_name || user?.username || id);
                },
            }),
            ui.contextMenus.add("channel-context", {
                icon: "icons/EyeDropper.svg",
                id: "vc-custom-group-dm-color",
                label: "Set Group DM Color",
                onClick(event) {
                    const id = event.channelId;
                    if (!id) return;
                    const channel = stores.channel(id);
                    if (Number(channel?.type) === 3) {
                        editColor(id, channel?.name || "Group DM");
                    } else {
                        native.showToast?.("CustomUserColors: right-click a Group DM or user to set a custom color.", "info");
                    }
                },
            }),
        );
    },

    stop() {
        active = false;
        while (cleanups.length) cleanups.pop()?.();
    },
});
