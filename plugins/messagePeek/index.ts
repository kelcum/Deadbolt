const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    hideMuted: {
        type: OptionType.BOOLEAN,
        description: "Hide message previews and timestamps for muted DMs and group chats.",
        default: false,
    },
});

definePlugin({
    name: "MessagePeek",
    description: "Shows the last message preview and timestamp in the Direct Messages list.",
    tags: ["Appearance", "Chat"],
    authors: [
        { name: "prism", id: "390884143749136386" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    settings,
});
