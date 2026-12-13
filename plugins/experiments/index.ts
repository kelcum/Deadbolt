const { OptionType, definePlugin, definePluginSettings, stores } = equicord;

const settings = definePluginSettings({
    toolbarDevMenu: {
        type: OptionType.BOOLEAN,
        description: "Change the Help (?) toolbar button (top right in chat) to Discord's developer menu",
        default: false,
        restartNeeded: true,
    },
});

definePlugin({
    name: "Experiments",
    description: "Enable Access to Experiments & other dev-only features in Discord!",
    tags: ["Developers", "Utility"],
    authors: [
        { name: "Megumin", id: "545581357812678656" },
        { name: "V", id: "343383572805058560" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "BanTheNons", id: "460478012794863637" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    settings,

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!data?.user || typeof data.user !== "object") return;
            const flags = Number(data.user.flags ?? 0);
            if ((flags & 1) === 0) {
                data.user.flags = flags | 1;
                return data;
            }
        },
        USER_UPDATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            const me = stores.me();
            if (me?.id && data.id && data.id !== me.id) return;
            const flags = Number(data.flags ?? 0);
            if ((flags & 1) === 0) {
                data.flags = flags | 1;
                return data;
            }
        },
    },
});
