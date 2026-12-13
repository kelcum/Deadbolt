const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    reactionCount: {
        description: "Number of reactions (0-42)",
        type: OptionType.NUMBER,
        restartNeeded: true,
        default: 5,
        onChange(value) {
            const clamped = Math.max(0, Math.min(42, Math.floor(Number(value) || 0)));
            if (clamped !== value) settings.store.reactionCount = clamped;
        },
    },
    frequentEmojis: {
        description: "Use frequently used emojis instead of favorite emojis",
        type: OptionType.BOOLEAN,
        restartNeeded: true,
        default: true,
    },
    rows: {
        description: "Rows of quick reactions to display",
        type: OptionType.SLIDER,
        default: 2,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
    },
    columns: {
        description: "Columns of quick reactions to display",
        type: OptionType.SLIDER,
        default: 4,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
    },
    compactMode: {
        description: "Scales the buttons to 75% of their original scale, whilst increasing the inner emoji to 125% scale. Emojis will be 93.75% of the original size. Recommended to have a minimum of 5 columns",
        type: OptionType.BOOLEAN,
        default: false,
    },
    scroll: {
        description: "Enable scrolling the list of emojis",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "MoreQuickReactions",
    description: "Improves the quick react buttons in the message context menu.",
    tags: ["Emotes", "Reactions", "Customisation", "Shortcuts"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Sqaaakoi", id: "259558259491340288" },
        { name: "i am me", id: "984392761929256980" },
    ],
    settings,
});
