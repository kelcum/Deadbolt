const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    zoomMultiplier: {
        type: OptionType.SLIDER,
        description: "Zoom multiplier",
        markers: [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        default: 4,
    },
});

definePlugin({
    name: "UnlockedAvatarZoom",
    description: "Allows you to zoom in further in the image crop tool when changing your avatar",
    tags: ["Media", "Utility"],
    authors: [{ name: "nakoyasha", id: "222069018507345921" }],
    settings,
});
