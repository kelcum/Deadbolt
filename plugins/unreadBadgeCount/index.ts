import { Devs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    showOnMutedChannels: {
        description: "Show unread count on muted channels",
        type: OptionType.BOOLEAN,
        default: false,
    },
    notificationCountLimit: {
        description: "Show +99 instead of true amount",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

definePlugin({
    name: "UnreadCountBadge",
    description: "Shows unread message count badges on channels in the channel list",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [Devs.Joona],
    settings,
});
