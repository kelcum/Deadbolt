const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    showAvatars: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show avatars in the typing indicator",
    },
    showRoleColors: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the typing indicator",
    },
    alternativeFormatting: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show a more useful message when several users are typing",
    },
    amITyping: {
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
        description: "Shows you if other people can see you typing",
    },
});

definePlugin({
    name: "TypingTweaks",
    description: "Show avatars and role colours in the typing indicator",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "zt", id: "289556910426816513" },
        { name: "sadan", id: "521819891141967883" },
        { name: "MrDiamond", id: "523338295644782592" },
    ],
    settings,
});
