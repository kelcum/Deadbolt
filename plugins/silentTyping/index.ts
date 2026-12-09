const { OptionType, definePlugin, definePluginSettings, native, log } = equicord;

const apply = (enabled: boolean) => {
    equicord.chatBar.refresh();
    if (!native.setSilentTyping) return log.warn("not supported on this Discord build");
    native.setSilentTyping(enabled);
};

let removeButton: (() => void) | undefined;

const showIcon = (shown: boolean) => {
    removeButton?.();
    removeButton = shown
        ? equicord.chatBar.add({
            icon: "Keyboard",
            tooltip: "Toggle Silent Typing",
            onClick() {
                settings.store.isEnabled = !settings.store.isEnabled;
            },
            isActive: () => settings.store.isEnabled,
        })
        : undefined;
};

const settings = definePluginSettings({
    isEnabled: {
        type: OptionType.BOOLEAN,
        description: "Hide that you are typing.",
        default: true,
        onChange: apply,
    },
    showIcon: {
        type: OptionType.BOOLEAN,
        description: "Show a button in the chat bar to toggle it.",
        default: false,
        onChange: showIcon,
    },
});

definePlugin({
    name: "SilentTyping",
    description: "Hide that you are typing.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Chat", "Privacy"],
    settings,
    start() {
        apply(settings.store.isEnabled);
        showIcon(settings.store.showIcon);
    },
    stop() {
        apply(false);
        removeButton = undefined;
    },
});
