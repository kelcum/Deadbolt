import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const ID = "PanicHide";

const settings = definePluginSettings({
    hotkey: {
        type: OptionType.STRING,
        description: "Key combination that hides and shows Discord, like Ctrl+Alt+H.",
        default: "Ctrl+Alt+H",
        isValid: (value: string) => /^((ctrl|alt|shift|meta)\+)+\w+$/i.test(value.replace(/\s/g, "")) || "Use at least one of Ctrl, Alt, Shift or Meta plus a key, like Ctrl+Alt+H.",
    },
});

let hidden = false;

function matches(event: Equicord.KeyEvent) {
    const parts = settings.store.hotkey.toLowerCase().replace(/\s/g, "").split("+");
    const key = parts[parts.length - 1];
    return event.ctrl === parts.includes("ctrl") && event.alt === parts.includes("alt") && event.shift === parts.includes("shift") && event.meta === parts.includes("meta")
        && (event.key.toLowerCase() === key || event.code?.toLowerCase() === `key${key}`);
}

function keydown(event: Equicord.KeyEvent) {
    if (matches(event)) {
        if (!event.repeat) {
            if (equicord.native.setScreenCover?.(ID, hidden ? null : [])) hidden = !hidden;
            else showToast?.("PanicHide is unavailable on this client.", "critical");
        }
        return false;
    }
    if (hidden && !(event.alt && event.key === "f4")) return false;
}

definePlugin({
    name: ID,
    description: "Press a hotkey to instantly hide Discord behind a blank screen, and press it again to bring it back.",
    tags: ["Privacy", "Shortcuts"],
    authors: [DeadboltDevs.K3],
    settings,

    gatewayBefore: { "equicord:keydown": keydown },

    stop() {
        hidden = false;
        equicord.native.setScreenCover?.(ID, null);
    },
});
