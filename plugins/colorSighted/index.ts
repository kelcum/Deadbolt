const { definePlugin, styles } = equicord;

const COLOR_SIGHTED_CSS = `
[class*="pointerEvents"] rect[mask*="status"],
[class*="dots_"] rect[mask*="status"],
svg[class*="mask_"] rect[mask*="status"] {
    mask: none !important;
    rx: 50% !important;
    ry: 50% !important;
}
`.trim();

let removeStyle: (() => void) | null = null;

definePlugin({
    name: "ColorSighted",
    description: "Removes the colorblind-friendly icons from statuses, just like 2015-2017 Discord",
    tags: ["Appearance", "Accessibility"],
    authors: [{ name: "lewisakura", id: "96269247411400704" }],

    start() {
        removeStyle = styles.register("color-sighted", COLOR_SIGHTED_CSS);
    },

    stop() {
        removeStyle?.();
        removeStyle = null;
    },
});
