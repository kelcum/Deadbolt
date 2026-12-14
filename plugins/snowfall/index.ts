const { OptionType, definePlugin, definePluginSettings, styles } = equicord;

const SNOWFALL_CSS = `
#snowfield {
    pointer-events: none;
    user-select: none;
    z-index: 100000;
    position: fixed;
    top: 0;
    left: 0;
    width: 100vw;
    height: 100vh;
}
.snowflake {
    position: absolute;
    color: #fff;
    line-height: 1;
    -webkit-font-smoothing: antialiased;
}
.snowflake-solid {
    border-radius: 50%;
    background: #ffffff;
}
.snowflake-image {
    filter: drop-shadow(0 0 2px rgba(255, 255, 255, 0.5));
}
`;

let disposeStyle: (() => void) | null = null;

const settings = definePluginSettings({
    about: {
        type: OptionType.COMPONENT,
        description: "Information",
        render: (): Equicord.UiNode => ({
            type: "notice",
            icon: "icons/ExperimentalSnowflake.svg",
            color: "info",
            text: "This plugin adds a christmas-y snowfall effect on top of Discord's interface. May cause some lag on lower end systems. Full GPUI particle overlay rendering requires a native overlay hook.",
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
    start() {
        disposeStyle = styles.register("snowfall", SNOWFALL_CSS);
    },
    stop() {
        disposeStyle?.();
        disposeStyle = null;
    },
});
