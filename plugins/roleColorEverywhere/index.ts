const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    chatMentions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in chat mentions (including in the message box)",
        restartNeeded: true,
    },
    memberList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in member list role headers",
        restartNeeded: true,
    },
    voiceUsers: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the voice chat user list",
        restartNeeded: true,
    },
    reactorsList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the reactors list",
        restartNeeded: true,
    },
    pollResults: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the poll results",
        restartNeeded: true,
    },
    colorChatMessages: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Color chat messages based on the author's role color",
        restartNeeded: true,
    },
    messageSaturation: {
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
    authors: [
        { name: "King Fish", id: "499400512559382538" },
        { name: "lewisakura", id: "96269247411400704" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Kyuuhachi", id: "236588665420251137" },
        { name: "jamesbt365", id: "158567567487795200" },
    ],
    settings,
});
