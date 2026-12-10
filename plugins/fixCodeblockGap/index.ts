const { definePlugin, styles } = equicord;

const STYLE_ID = "fix-codeblock-gap";
const STYLE_CSS = `
pre { margin-bottom: 0 !important; }
pre + br, code + br { display: none !important; }
`;

definePlugin({
    name: "FixCodeblockGap",
    description: "Removes the gap between codeblocks and text below it",
    tags: ["Appearance"],
    authors: [{ name: "Grzesiek11", id: "368475654662127616" }],

    start() {
        styles.register(STYLE_ID, STYLE_CSS);
    },

    stop() {
        styles.unregister(STYLE_ID);
    },
});
