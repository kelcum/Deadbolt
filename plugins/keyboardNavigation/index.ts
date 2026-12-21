import { definePluginSettings, migrateSettingFromStorage } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const DEFAULT_HOTKEY = ["Control", "Shift", "P"];

function getHotkey(): string[] {
    const keys = settings.store.hotkey;
    return Array.isArray(keys) && keys.length > 0 ? keys : DEFAULT_HOTKEY;
}

function formatHotkey(): string {
    return getHotkey().map(k => k.charAt(0).toUpperCase() + k.slice(1)).join(" + ");
}

const settings = definePluginSettings({
    hotkey: {
        description: "The hotkey to open the command palette.",
        type: OptionType.COMPONENT,
        default: DEFAULT_HOTKEY,
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "input",
                                id: "kb-nav-hotkey",
                                value: formatHotkey(),
                                placeholder: "Control + Shift + P",
                                action: "set-hotkey",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const parsed = value.split("+").map(s => s.trim()).filter(Boolean);
                settings.store.hotkey = parsed.length ? parsed : DEFAULT_HOTKEY;
            }
        },
    },
    allowMouseControl: {
        description: "Allow the mouse to control the command palette.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "KeyboardNavigation",
    description: "Allows you to navigate the UI with a keyboard.",
    tags: ["Accessibility", "Shortcuts"],
    authors: [Devs.Ethan],
    settings,
});

migrateSettingFromStorage("hotkey", "hotkey", keys =>
    Array.isArray(keys) && keys.length > 0 && keys.every(key => typeof key === "string" && key.trim().length > 0));
