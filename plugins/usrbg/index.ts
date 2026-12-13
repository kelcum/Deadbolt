const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    nitroFirst: {
        description: "Banner to use if both Nitro and USRBG banners are present",
        type: OptionType.SELECT,
        options: [
            { label: "Nitro banner", value: true, default: true },
            { label: "USRBG banner", value: false },
        ],
    },
    voiceBackground: {
        description: "Use USRBG banners as voice chat backgrounds",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "USRBG",
    description: "Displays user banners from USRBG, allowing anyone to get a banner without Nitro",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "katlyn", id: "250322741406859265" },
        { name: "pylix", id: "492949202121261067" },
        { name: "TheKodeToad", id: "706152404072267788" },
    ],
    settings,
});
