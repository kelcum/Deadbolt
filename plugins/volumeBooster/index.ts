const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    multiplier: {
        // The native VolumeBooster hook reads this setting directly.
        description: "Volume Multiplier",
        type: OptionType.SLIDER,
        markers: [1, 1.5, 2, 2.5, 3, 3.5, 4, 4.5, 5],
        default: 2,
    },
});

definePlugin({
    name: "VolumeBooster",
    description: "Allows you to set the user and stream volume above the default maximum",
    tags: ["Voice", "Utility"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "sadan", id: "521819891141967883" },
    ],
    settings,
});
