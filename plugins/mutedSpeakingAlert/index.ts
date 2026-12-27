import { playAudio } from "@api/AudioPlayer";
import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { WindowStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { selfVoiceState, toggleSelfMute } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const PAUSE = 3000;

const settings = definePluginSettings({
    onlyInBackground: {
        type: OptionType.BOOLEAN,
        description: "Only alert while Discord is in the background, since Discord already shows a small tooltip when its window is open.",
        default: true,
    },
    sound: {
        type: OptionType.BOOLEAN,
        description: "Play a sound when you talk while muted.",
        default: true,
    },
    volume: {
        type: OptionType.SLIDER,
        description: "Volume of the alert sound.",
        markers: [0, 25, 50, 75, 100],
        default: 50,
    },
    notification: {
        type: OptionType.BOOLEAN,
        description: "Show a notification you can click to unmute.",
        default: true,
    },
    cooldown: {
        type: OptionType.SLIDER,
        description: "Seconds to wait before alerting again.",
        markers: [5, 15, 30, 60, 120],
        default: 30,
    },
});

let lastHeard = 0;
let lastAlert = 0;

definePlugin({
    name: "MutedSpeakingAlert",
    description: "Plays a sound and shows a notification when you talk while muted in voice, even when Discord is in the background.",
    tags: ["Voice", "Notifications"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        "equicord:speaking-while-muted"() {
            const now = Date.now();
            const started = now - lastHeard > PAUSE;
            lastHeard = now;

            const { onlyInBackground, sound, volume, notification, cooldown } = settings.store;
            const voice = selfVoiceState?.();
            if (!started || !voice?.mute || voice.deaf) return;
            if (onlyInBackground && WindowStore.isFocused()) return;
            if (now - lastAlert < cooldown * 1000) return;
            lastAlert = now;

            if (sound) playAudio("mute", { volume });
            if (notification) showNotification({
                title: "You're muted",
                body: "You started talking while muted. Click to unmute.",
                noPersist: true,
                onClick() {
                    if (selfVoiceState?.()?.mute) toggleSelfMute?.();
                },
            });
        },
    },

    stop() {
        lastHeard = 0;
        lastAlert = 0;
    },
});
