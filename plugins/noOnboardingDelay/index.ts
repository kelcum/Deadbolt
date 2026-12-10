const { definePlugin, styles } = equicord;

const STYLE_ID = "no-onboarding-delay";
const STYLE_CSS = `
[class*="onboarding"],
[class*="onboarding"] *,
[class*="welcomeModal"],
[class*="welcomeCover"] {
    animation-duration: 0s !important;
    animation-delay: 0s !important;
    transition-duration: 0s !important;
    transition-delay: 0s !important;
}
`;

let removeStyle: (() => void) | undefined;

definePlugin({
    name: "NoOnboardingDelay",
    description: "Skips the slow and annoying onboarding delay",
    tags: ["Utility", "Servers"],
    authors: [{ name: "nekohaxx", id: "1176270221628153886" }],

    start() {
        removeStyle = styles.register(STYLE_ID, STYLE_CSS);
    },

    stop() {
        removeStyle?.();
        removeStyle = undefined;
    },
});
