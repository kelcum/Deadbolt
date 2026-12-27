import { refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { addMentionAccessory } from "@utils/mentionAccessory";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    mentionsBelow: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "List tagged people and roles in their role color below the message.",
        onChange: () => refreshMessageAccessories(),
    },
    chatMentions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in chat mentions (including in the message box)",
        onChange: () => refreshMessageAccessories(),
    },
    memberList: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in member list role headers",
        restartNeeded: true,
    },
    voiceUsers: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the voice chat user list",
        restartNeeded: true,
    },
    reactorsList: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the reactors list",
        restartNeeded: true,
    },
    pollResults: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the poll results",
        restartNeeded: true,
    },
    colorChatMessages: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: false,
        description: "Color chat messages based on the author's role color",
        restartNeeded: true,
    },
    messageSaturation: {
        hidden: true,
        type: OptionType.SLIDER,
        description: "Intensity of message coloring.",
        markers: [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
        default: 30,
    },
});

definePlugin({
    name: "RoleColorEverywhere",
    description: "Adds the top role color anywhere possible",
    tags: ["Roles", "Appearance"],
    authors: [Devs.KingFish, Devs.lewisakura, Devs.AutumnVN, Devs.Kyuuhachi, Devs.jamesbt365],
    isVencord: true,
    settings,

    start() {
        addMentionAccessory("RoleColorEverywhere");
        refreshMessageAccessories();
    },

    stop() {
        removeMessageAccessory("RoleColorEverywhere");
        refreshMessageAccessories();
    },
});
