import { ChannelType, type Message } from "../shared/discord";

const { OptionType, definePlugin, definePluginSettings, actions, notifications, stores, log } = equicord;

const settings = definePluginSettings({
    friends: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Notify when friends send messages in servers"
    },
    mentions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Notify when someone @mentions you directly"
    },
    dms: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Notify for direct messages (DMs)"
    },
    showInActive: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show notifications even for currently active channel"
    },
    ignoreMuted: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Skip notifications from muted servers, channels, or users"
    }
});

function formatContent(message: Message) {
    let content = message.content || "";
    message.mentions?.forEach(user => {
        content = content.replace(new RegExp(`<@!?${user.id}>`, "g"), `@${user.username}`);
    });
    return content.slice(0, 200) + (content.length > 200 ? "..." : "");
}

function checkIfMuted(channel: Equicord.RawChannel) {
    if (!settings.store.ignoreMuted) return false;

    if (stores.isMuted(channel.id)) return true;

    const isDM = [ChannelType.Dm, ChannelType.GroupDm].includes(channel.type);
    if (isDM) {
        const recipientIds = channel.recipient_ids ?? channel.recipients?.map(user => user.id) ?? [];
        for (const userId of recipientIds) {
            if (stores.isBlocked(userId)) return true;
        }
    }

    return false;
}

function isUserBlocked(userId: string) {
    return settings.store.ignoreMuted && stores.isBlocked(userId);
}

definePlugin({
    name: "PingNotifications",
    description: "Customizable notifications with improved mention formatting",
    tags: ["Chat", "Friends", "Notifications", "Servers"],
    authors: [{ name: "smuki", id: "691517398523576331" }],
    settings,

    gateway: {
        MESSAGE_CREATE(message: Message) {
            try {
                if (!message?.channel_id) return;

                const channel = stores.channel(message.channel_id);
                const currentUser = stores.currentUser();

                if (!channel || !currentUser) return;
                if (message.author?.id === currentUser.id) return;

                const isDM = [ChannelType.Dm, ChannelType.GroupDm].includes(channel.type);

                if (checkIfMuted(channel)) return;
                if (isUserBlocked(message.author.id)) return;
                if (!settings.store.showInActive && channel.id === actions.getChannelId()) return;
                if (stores.presence(currentUser.id)?.status === "dnd") return;

                const author = stores.user(message.author.id) ?? message.author;
                const channelName = channel.name || (isDM ? "DM" : "Group");
                const body = formatContent(message);

                let shouldNotify = false;

                if (settings.store.mentions && message.mentions?.some(u => u.id === currentUser.id)) {
                    shouldNotify = true;
                } else if (settings.store.friends && stores.isFriend(message.author.id) && !isDM) {
                    shouldNotify = true;
                } else if (isDM && settings.store.dms) {
                    shouldNotify = true;
                }

                if (shouldNotify) {
                    const avatar = author.avatar
                        ? `https://cdn.discordapp.com/avatars/${author.id}/${author.avatar}.png?size=128`
                        : `https://cdn.discordapp.com/embed/avatars/${author.discriminator && author.discriminator !== "0" ? Number(author.discriminator) % 5 : Number((BigInt(author.id) >> 22n) % 6n)}.png`;
                    notifications.show({
                        title: `${author.username} in ${channelName}`,
                        body,
                        icon: avatar,
                        onClick: () => actions.jumpToMessage(channel.id, message.id, channel.guild_id)
                    });
                }
            } catch (err) {
                log.error("Error:", err);
            }
        }
    }
});
