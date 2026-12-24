import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { AudioType } from "@api/AudioPlayer";
import { PresenceStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const LISTENING = 2;

migratePluginSettings("QuietPings", "Quiet pings");

const settings = definePluginSettings({
    mode: {
        type: OptionType.SELECT,
        description: "What to do with Discord's notification sounds while music is playing.",
        options: [
            { label: "Lower the volume", value: "lower", default: true },
            { label: "Mute completely", value: "mute" },
        ],
    },
    maxVolume: {
        type: OptionType.SLIDER,
        description: "Loudest a notification sound can be while listening (only for \"Lower the volume\").",
        markers: [0, 10, 25, 40, 60, 80],
        default: 25,
    },
});

definePlugin({
    name: "QuietPings",
    description: "Lowers or mutes Discord's notification sounds while you're listening to music, so a ping doesn't blast over your song. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Media", "Notifications"],
    settings,

    audioProcessor(data) {
        if (data.type !== AudioType.DISCORD || !PresenceStore.getStatus().activities.some(activity => activity.type === LISTENING)) return;
        data.volume = settings.store.mode === "mute" ? 0 : Math.min(data.volume, settings.store.maxVolume);
    },
});
