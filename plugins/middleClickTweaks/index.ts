const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    openScope: {
        type: OptionType.SELECT,
        description: "Prevent middle clicking on these content types from opening them.",
        options: [
            { label: "Links", value: "links" },
            { label: "Media", value: "media" },
            { label: "Links & Media", value: "both" },
            { label: "None", value: "none", default: true },
        ],
    },
    pasteScope: {
        type: OptionType.SELECT,
        description: "Prevent middle click from pasting during these situations.",
        options: [
            { label: "Always Prevent Middle Click Pasting", value: "always", default: true },
            { label: "Only Prevent When Text Area Not Focused", value: "focus" },
        ],
    },
    pasteThreshold: {
        type: OptionType.NUMBER,
        description: "Milliseconds until pasting is enabled again after a middle click.",
        default: 100,
        onChange(newValue) {
            if (!Number.isFinite(newValue) || newValue < 1) {
                settings.store.pasteThreshold = 1;
            }
        },
    },
});

definePlugin({
    name: "MiddleClickTweaks",
    description: "Various middle click tweaks, such as with pasting and link opening.",
    tags: ["Utility"],
    authors: [
        { name: "Etorix", id: "94597845868355584" },
        { name: "korzi", id: "740966310875365416" },
    ],
    settings,
});
