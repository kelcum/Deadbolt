const { OptionType, definePlugin, definePluginSettings, styles } = equicord;

const STYLE_ID = "character-counter";
const CHAR_COUNTER_CSS = `
.vc-charCounter-counter {
    font-size: 12px;
    color: var(--text-muted);
    position: absolute;
    bottom: 4px;
    right: 11px;
    pointer-events: none;
    z-index: 2;
    background: transparent;
    transition: color 0.3s ease;
}
.vc-charCounter-count { transition: color 0.3s ease; }
.vc-charCounter-selected { color: var(--brand-500); }
`.trim();

const settings = definePluginSettings({
    colorEffects: {
        type: OptionType.BOOLEAN,
        description: "Enable yellow/red colouring as you get closer to the character limit",
        default: true,
    },
});

definePlugin({
    name: "CharacterCounter",
    description: "Adds a character counter to the chat input",
    tags: ["Utility"],
    authors: [
        { name: "thororen", id: "848339671629299742" },
        { name: "creations", id: "209830981060788225" },
    ],
    settings,

    start() {
        styles.register(STYLE_ID, CHAR_COUNTER_CSS);
    },

    stop() {
        styles.unregister(STYLE_ID);
    },
});
