const { OptionType, definePlugin, definePluginSettings, native, log } = equicord;

const apply = (enabled: boolean) => {
    if (!native.setSilentTyping) return log.warn("not supported on this Discord build");
    native.setSilentTyping(enabled);
};

const settings = definePluginSettings({
    isEnabled: {
        type: OptionType.BOOLEAN,
        description: "Hide that you are typing.",
        default: true,
        onChange: apply,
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
    },
    stop() {
        apply(false);
    },
});
