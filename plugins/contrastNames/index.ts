import { definePluginSettings } from "@api/Settings";
import { onThemeChange } from "@api/Styles";
import { getLegacyUserSetting } from "@api/UserSettings";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const BACKGROUNDS: Record<string, string> = { light: "#ffffff", dark: "#1a1a1e", darker: "#121214", midnight: "#000000" };

let unsubscribe: (() => void) | undefined;

const settings = definePluginSettings({
    minContrast: {
        type: OptionType.SLIDER,
        description: "Lowest contrast a name may have against the chat background. Higher is easier to read.",
        markers: [2, 3, 4, 4.5],
        default: 3,
        stickToMarkers: false,
        onChange: apply,
    },
});

function apply() {
    const theme = String(getLegacyUserSetting("theme", "dark"));
    equicord.native.setNameContrast?.({ min: settings.store.minContrast, background: BACKGROUNDS[theme] ?? BACKGROUNDS.dark });
}

definePlugin({
    name: "ContrastNames",
    description: "Lightens or darkens role colored names in chat that are hard to read against your theme's background.",
    tags: ["Accessibility", "Appearance"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        READY: apply,
        USER_SETTINGS_PROTO_UPDATE: apply,
    },

    start() {
        unsubscribe = onThemeChange(apply);
        apply();
    },

    stop() {
        unsubscribe?.();
        unsubscribe = undefined;
        equicord.native.setNameContrast?.(null);
    },
});
