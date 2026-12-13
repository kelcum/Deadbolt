const { OptionType, definePlugin, definePluginSettings, storage, styles } = equicord;

const HOTKEY_KEY = "hotkey";
const DEFAULT_HOTKEY = ["Control", "Shift", "P"];
const PALETTE_CSS = `.vc-command-palette-root {
    border-radius: 10px;
    overflow: hidden;
    background-color: var(--background-base-low);
}
.vc-command-palette-option {
    padding: 5px 5px 5px 0.8rem;
    background-color: var(--background-base-low);
    color: var(--white-500);
    text-align: left;
}
.vc-command-palette-key-hover {
    padding: 5px 5px 5px 0.8rem;
    background-color: var(--background-mod-strong);
    border-radius: 3px;
}
.vc-command-palette-option-container {
    display: grid;
    gap: 2px;
    margin: 0 0.8rem;
}`;
let removePaletteStyle: (() => void) | null = null;

function getHotkey(): string[] {
    const keys = storage.get<string[]>(HOTKEY_KEY, DEFAULT_HOTKEY);
    return Array.isArray(keys) && keys.length > 0 ? keys : DEFAULT_HOTKEY;
}

function formatHotkey(): string {
    return getHotkey().map(k => k.charAt(0).toUpperCase() + k.slice(1)).join(" + ");
}

const settings = definePluginSettings({
    hotkey: {
        description: "The hotkey to open the command palette.",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "input",
                                id: "kb-nav-hotkey",
                                value: formatHotkey(),
                                placeholder: "Control + Shift + P",
                                action: "set-hotkey",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const parsed = value.split("+").map(s => s.trim()).filter(Boolean);
                storage.set(HOTKEY_KEY, parsed.length ? parsed : DEFAULT_HOTKEY);
            }
        },
    },
    allowMouseControl: {
        description: "Allow the mouse to control the command palette.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "KeyboardNavigation",
    description: "Allows you to navigate the UI with a keyboard.",
    tags: ["Accessibility", "Shortcuts"],
    authors: [{ name: "Ethan", id: "721717126523781240" }],
    settings,

    start() {
        removePaletteStyle = styles.register("vc-command-palette", PALETTE_CSS);
    },

    stop() {
        removePaletteStyle?.();
        removePaletteStyle = null;
    },
});
