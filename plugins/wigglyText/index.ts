const { OptionType, definePlugin, definePluginSettings, styles } = equicord;

const STYLE_ID = "wiggly-text-keyframes";
let running = false;

const dirMap = {
    x: "0.6s wiggle-wavy-x alternate ease-in-out infinite",
    y: "1.2s wiggle-wavy-y linear infinite",
};

const settings = definePluginSettings({
    intensity: {
        type: OptionType.SLIDER,
        description: "Animation intensity in px",
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 4,
        onChange() {
            if (running) updateStyles();
        },
    },
});

function updateStyles(): void {
    const inten = `${Number(settings.store.intensity) || 4}px`;
    styles.register(
        STYLE_ID,
        `
.wiggle-inner {
    position: relative;
    top: 0;
    left: 0;
}
.wiggle-inner.wiggle-inner-x {
    animation: ${dirMap.x};
}
.wiggle-inner.wiggle-inner-y {
    animation: ${dirMap.y};
}
.wiggle-inner.wiggle-inner-xy {
    animation: ${dirMap.x}, ${dirMap.y};
}
@keyframes wiggle-wavy-x {
    from { left: -${inten}; }
    to { left: ${inten}; }
}
@keyframes wiggle-wavy-y {
    0% { top: 0; animation-timing-function: ease-out; }
    25% { top: -${inten}; animation-timing-function: ease-in; }
    50% { top: 0; animation-timing-function: ease-out; }
    75% { top: ${inten}; animation-timing-function: ease-in; }
}`.trim(),
    );
}

definePlugin({
    name: "WigglyText",
    description: "Adds a new markdown formatting that makes text wiggly.",
    tags: ["Appearance", "Customisation", "Fun"],
    authors: [{ name: "Nexpid", id: "853550207039832084" }],
    settings,

    start() {
        running = true;
        updateStyles();
    },

    stop() {
        running = false;
        styles.unregister(STYLE_ID);
    },

    commands: [
        {
            name: "wiggly",
            description: "Wrap text in wiggly markdown syntax (<~x~>, ^~y~^, )~xy~( or ~text~)",
            usage: "/wiggly [-x|-y|-xy] <text>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) return { cancel: true };
                const first = ctx.args[0]?.toLowerCase();
                if (first === "-x" || first === "-y" || first === "-xy") {
                    const text = raw.slice(first.length).trim();
                    if (!text) return { cancel: true };
                    if (first === "-x") return { content: `<~${text}~>` };
                    if (first === "-y") return { content: `^~${text}~^` };
                    return { content: `)~${text}~(` };
                }
                return { content: `~${raw}~` };
            },
        },
    ],
});
