import type { Message } from "../shared/discord";
import { ids } from "../shared/text";

const { OptionType, definePlugin, definePluginSettings, stores } = equicord;

const settings = definePluginSettings({
    alwaysPingOnReply: {
        type: OptionType.BOOLEAN,
        description: "Always get pinged when someone replies to your messages",
        default: false,
    },
    replyPingWhitelist: {
        type: OptionType.STRING,
        description: "Comma-separated list of User IDs to always receive reply pings from",
        default: "",
        disabled() { return this.store.alwaysPingOnReply; },
    },
    replyPingBlacklist: {
        type: OptionType.STRING,
        description: "Comma-separated list of User IDs to never receive reply pings from",
        default: "",
    }
});

definePlugin({
    name: "ReplyPingControl",
    description: "Control whether to always or never get pinged on message replies, with whitelist and blacklist features",
    tags: ["Chat", "Notifications"],
    authors: [
        { name: "ant0n", id: "145224646868860928" },
        { name: "MrDiamond", id: "523338295644782592" },
        { name: "Key", id: "1230319937155760131" },
    ],
    settings,
    gatewayBefore: {
        MESSAGE_CREATE(message: Message) {
            const user = stores.currentUser();
            if (!user || message.author.id === user.id) return;

            const ref = message.message_reference;
            const repliedMessage = message.referenced_message ?? (ref?.channel_id && ref.message_id ? stores.message(ref.channel_id, ref.message_id) : undefined);
            if (!repliedMessage || repliedMessage.author.id !== user.id) return;

            const { replyPingBlacklist, replyPingWhitelist, alwaysPingOnReply } = settings.store;
            const authorId = message.author.id;
            const others = message.mentions.filter(mention => mention.id !== user.id);

            if (ids(replyPingBlacklist).includes(authorId)) {
                return { ...message, mentions: others };
            }

            const isWhitelisted = ids(replyPingWhitelist).includes(authorId);

            if (isWhitelisted || alwaysPingOnReply) {
                if (!message.mentions.some(mention => mention.id === user.id)) {
                    return { ...message, mentions: [...message.mentions, user] };
                }
            } else {
                return { ...message, mentions: others };
            }
        },
    },
});
