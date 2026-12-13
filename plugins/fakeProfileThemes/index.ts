const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    nitroFirst: {
        description: "Default color source if both are present",
        type: OptionType.SELECT,
        default: true,
        options: [
            { label: "Nitro colors", value: true, default: true },
            { label: "Fake colors", value: false },
        ],
    },
});

definePlugin({
    name: "FakeProfileThemes",
    description: "Allows profile theming by hiding the colors in your bio thanks to invisible 3y3 encoding",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Alyxia Sother", id: "952185386350829688" },
        { name: "Remty", id: "335055032204656642" },
    ],
    settings,
});
