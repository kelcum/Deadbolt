const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    amount: {
        type: OptionType.NUMBER,
        description: "amount of clicks to trigger crossant",
        default: 10,
    },
});

definePlugin({
    name: "Equissant",
    description: "Crossant every specified amount of clicks :trolley:",
    tags: ["Fun"],
    authors: [
        { name: "SomeAspy", id: "516750892372852754" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,
});
