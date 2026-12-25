import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const BURST_ANIMATION_MS = 3000;
let activeBurstTimestamps: number[] = [];

const settings = definePluginSettings({
    superReactByDefault: {
        type: OptionType.BOOLEAN,
        description: "Default to Super Reactions in MoreQuickReactions",
        default: true,
    },
    unlimitedSuperReactionPlaying: {
        type: OptionType.BOOLEAN,
        description: "Show all incoming Super Reaction colors",
        default: false,
    },
    superReactionPlayingLimit: {
        description: "Max colored Super Reactions per 3 seconds",
        type: OptionType.SLIDER,
        default: 20,
        markers: [0, 5, 10, 20, 40, 60, 80, 100],
        disabled() { return this.store.unlimitedSuperReactionPlaying; },
    },
});

definePlugin({
    name: "SuperReactionTweaks",
    description: "Set the Quick Reactions default and limit incoming Super Reaction colors",
    tags: ["Reactions", "Emotes"],
    authors: [Devs.FieryFlames, Devs.ant0n],
    isVencord: true,
    settings,

    start() {
        activeBurstTimestamps = [];
    },

    stop() {
        activeBurstTimestamps = [];
    },

    gatewayBefore: {
        MESSAGE_REACTION_ADD(data: any) {
            if ((!data?.burst && data?.type !== 1) || !data.burst_colors?.length || settings.store.unlimitedSuperReactionPlaying) return;
            const now = Date.now();
            activeBurstTimestamps = activeBurstTimestamps.filter(ts => now - ts < BURST_ANIMATION_MS);
            if (activeBurstTimestamps.length < settings.store.superReactionPlayingLimit) {
                activeBurstTimestamps.push(now);
                return;
            }
            const next = { ...data };
            delete next.burst_colors;
            return next;
        },
    },
});
