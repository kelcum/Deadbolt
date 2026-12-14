const { OptionType, definePlugin, definePluginSettings, notifications, stores, native } = equicord;

const settings = definePluginSettings({
    users: {
        type: OptionType.STRING,
        description: "Comma separated list of user ids to get message toasts for",
        default: "",
        onChange(value: string) {
            if (!value) return;
            const invalid = value.split(",").map(id => id.trim()).filter(id => id && !/^\d+$/.test(id));
            if (invalid.length > 0) {
                native.showToast?.(`${invalid[0]} isn't a valid user id`, "warning");
            }
        },
    },
});

definePlugin({
    name: "MessageNotifier",
    description: "Get toasts for when chosen users send a message",
    authors: [
        { name: "cassie", id: "280411966126948353" },
        { name: "mochie", id: "1043599230247374869" },
    ],
    tags: ["Chat", "Notifications"],
    settings,

    gateway: {
        MESSAGE_CREATE(message: {
            id?: string;
            type?: number;
            channel_id?: string;
            guild_id?: string;
            author?: { id?: string; username?: string; global_name?: string | null; avatar?: string | null };
        }) {
            if (!message?.author?.id || message.type !== 0) return;

            const userIds = settings.store.users.split(",").map(id => id.trim()).filter(Boolean);
            if (!userIds.includes(message.author.id)) return;

            const rel = stores.relationship(message.author.id);
            const username = rel?.nickname ?? message.author.global_name ?? message.author.username ?? message.author.id;
            const channel = message.channel_id ? stores.channel(message.channel_id) : undefined;
            const guildId = message.guild_id ?? channel?.guild_id;
            const guild = guildId ? stores.guild(guildId) : undefined;
            const locationName = guild
                ? `${guild.name}#${channel?.name ?? message.channel_id ?? "unknown"}`
                : channel?.name ?? "their dms";
            const icon = message.author.avatar
                ? `https://cdn.discordapp.com/avatars/${message.author.id}/${message.author.avatar}.${message.author.avatar.startsWith("a_") ? "gif" : "png"}`
                : undefined;

            notifications.show({
                title: `${username} sent a message`,
                body: `Click to jump to ${locationName}`,
                ...(icon ? { icon } : {}),
                onClick: () => native.openChannel?.(message.channel_id!, guildId ?? null, message.id),
            });
        },
    },
});
