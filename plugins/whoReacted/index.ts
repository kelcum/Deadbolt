
const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    clickableAvatars: {
        description: "While this is enabled, clicking a reacting user's avatar will open their profile instead of adding the reaction",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "WhoReacted",
    description: "Renders the avatars of users who reacted to a message",
    tags: ["Reactions", "Chat", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Kanna", id: "317728561106518019" },
        { name: "newwares", id: "421405303951851520" },
        { name: "paige", id: "1375697625864601650" },
    ],
    settings,
});
