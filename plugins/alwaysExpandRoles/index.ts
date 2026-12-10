const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    hideArrow: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Hide Arrow",
        restartNeeded: true,
    },
});

definePlugin({
    name: "AlwaysExpandRoles",
    description: "Always expands the role list in profile popouts",
    tags: ["Appearance", "Roles"],
    authors: [{ name: "Chloe", id: "1084592643784331324" }],
    settings,
});
