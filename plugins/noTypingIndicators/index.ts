const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    servers: {
        type: OptionType.BOOLEAN,
        description: "Hide typing in servers.",
        default: true,
    },
    directMessages: {
        type: OptionType.BOOLEAN,
        description: "Hide typing in direct messages.",
        default: true,
    },
});

definePlugin({
    name: "NoTypingIndicators",
    description: "Hide when other people are typing.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Chat"],
    settings,
    gatewayBefore: {
        TYPING_START(data: { guild_id?: string | null; } | null | undefined) {
            if (!data) return;
            if (data.guild_id ? settings.store.servers : settings.store.directMessages) return false;
        },
    },
});
