const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    sortByAffinity: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Whether to sort implicit relationships by their affinity to you.",
        restartNeeded: true,
    },
});

definePlugin({
    name: "ImplicitRelationships",
    description: "Shows your implicit relationships in the Friends tab.",
    tags: ["Friends", "Servers"],
    authors: [{ name: "Dolfies", id: "852892297661906993" }],
    settings,
});
