import { EquicordDevs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    isEnabled: {
        description: "Enable automatic restart after idle",
        type: OptionType.BOOLEAN,
        default: true,
    },
    idleMinutes: {
        description: "Minutes of inactivity before restarting (when not in VC)",
        type: OptionType.SLIDER,
        markers: [5, 10, 15, 30, 60, 120],
        default: 30,
    },
});

definePlugin({
    name: "IdleAutoRestart",
    description: "Automatically restarts the client after being idle for a configurable amount of time, but avoids restarting while you are in VC.",
    tags: ["Utility"],
    authors: [EquicordDevs.SteelTech],
    settings,
});
