import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin, { OptionType } from "@utils/types";

let running = false;
let channelId: string | null = null;

function apply(): void {
    if (!running || !equicord.native.selfVoiceState?.()) return;
    const { rawVoice, disableEchoCancellation, disableNoiseSuppression, disableAutoGainControl } = settings.store;
    equicord.native.disableVoiceProcessing?.(
        rawVoice || disableEchoCancellation,
        rawVoice || disableNoiseSuppression,
        rawVoice || disableAutoGainControl,
    );
}

const settings = definePluginSettings({
    rawVoice: {
        type: OptionType.BOOLEAN,
        description: "Turns off echo cancellation, noise suppression and automatic gain control. Overrides the three individual toggles below.",
        default: true,
        onChange: apply,
    },
    disableEchoCancellation: {
        type: OptionType.BOOLEAN,
        description: "Disable echo cancellation. Ignored when Raw Voice is on.",
        default: true,
        onChange: apply,
    },
    disableNoiseSuppression: {
        type: OptionType.BOOLEAN,
        description: "Disable noise suppression. Ignored when Raw Voice is on.",
        default: true,
        onChange: apply,
    },
    disableAutoGainControl: {
        type: OptionType.BOOLEAN,
        description: "Disable automatic gain control. Ignored when Raw Voice is on.",
        default: true,
        onChange: apply,
    },
});

definePlugin({
    name: "BetterMicQuality",
    description: "Turns off Discord's mic processing each time you join a voice channel. It stays off after disabling the plugin until you turn it back on in Voice & Video settings.",
    tags: ["Voice"],
    authors: [DeadboltDevs.m0pu],
    settings,

    gateway: {
        VOICE_STATE_UPDATE(state: { user_id?: string; channel_id?: string | null; }) {
            if (state.user_id !== UserStore.getCurrentUser()?.id) return;
            const next = state.channel_id ?? null;
            if (next === channelId) return;
            channelId = next;
            if (next) apply();
        },
    },

    start() {
        running = true;
        channelId = null;
        if (!equicord.native.disableVoiceProcessing) log.warn("Voice processing controls are not available on this build.");
        apply();
    },

    stop() {
        running = false;
    },
});
