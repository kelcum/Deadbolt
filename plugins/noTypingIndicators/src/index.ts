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
    settings,
    gatewayBefore: {
        TYPING_START(data: { guild_id?: string; }) {
            if (data.guild_id ? settings.store.servers : settings.store.directMessages) return false;
        },
    },
});
