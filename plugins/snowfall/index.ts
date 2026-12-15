const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    about: {
        type: OptionType.COMPONENT,
        render: (): Equicord.UiNode => ({
            type: "stack",
            gap: 8,
            children: [
                { type: "heading", title: "Information" },
                { type: "text", text: "This plugin adds a christmas-y snowfall effect on top of Discord's interface. You can change the type of snow in the settings below." },
                { type: "text", text: "NOTE: While on most computers this plugin will not impact performance any more than your average Equicord extension, it may cause some lag on lower end systems." },
            ],
        }),
    },
    typeOfSnow: {
        description: "Change the type of snow displayed (Affects performance).",
        type: OptionType.SELECT,
        options: [
            { label: "Solid (Highest Performance)", value: "solid" },
            { label: "Text (Medium Performance)", value: "text", default: true },
            { label: "Image (Lowest Performance)", value: "image" },
        ],
    },
    maxSize: {
        description: "Maximum snowflake size",
        type: OptionType.SLIDER,
        default: 30,
        markers: [10, 20, 30, 40, 50],
    },
    speed: {
        description: "Snowfall speed (higher = faster fall)",
        type: OptionType.SLIDER,
        default: 50,
        markers: [50, 100, 200, 300, 400, 500],
    },
    flakesPerSecond: {
        description: "Snowflakes per second (higher = denser snowfall)",
        type: OptionType.SLIDER,
        default: 5,
        markers: [1, 5, 10, 20, 40, 60],
        min: 1,
        max: 60,
    },
});

definePlugin({
    name: "Snowfall",
    description: "Let it snow on Discord",
    tags: ["Appearance"],
    authors: [
        { name: "ZcraftElite", id: "926788037785047050" },
        { name: "square", id: "219363409097916416" },
    ],
    settings,
});
