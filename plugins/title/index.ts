const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    title: {
        type: OptionType.STRING,
        default: "Equicord",
        description: "Window title prefix",
    },
});

definePlugin({
    name: "Title",
    description: "Replaces the window title prefix",
    tags: ["Customisation"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],
    settings,
});
