const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    quoteFont: {
        type: OptionType.SELECT,
        description: "Font for quote text (author/username always use M PLUS Rounded 1c)",
        options: [
            { label: "M PLUS Rounded 1c", value: "M PLUS Rounded 1c", default: true },
            { label: "Open Sans", value: "Open Sans" },
            { label: "Momo Signature", value: "Momo Signature" },
            { label: "Lora", value: "Lora" },
            { label: "Merriweather", value: "Merriweather" },
        ],
    },
    watermark: {
        type: OptionType.STRING,
        description: "Custom watermark text (max 32 characters)",
        default: "Made with Equicord",
    },
    grayscale: {
        type: OptionType.BOOLEAN,
        description: "Enable grayscale by default",
        default: true,
        hidden: true,
    },
    showWatermark: {
        type: OptionType.BOOLEAN,
        description: "Show watermark by default",
        default: false,
        hidden: true,
    },
    saveAsGif: {
        type: OptionType.BOOLEAN,
        description: "Save as GIF by default",
        default: false,
        hidden: true,
    },
});

definePlugin({
    name: "Quoter",
    description: "Adds the ability to create an inspirational quote image from a message.",
    tags: ["Chat"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "thororen", id: "848339671629299742" },
        { name: "neoarz", id: "218675193592283137" },
        { name: "prism", id: "390884143749136386" },
    ],
    settings,
});
