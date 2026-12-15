import { Devs, EquicordDevs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    hideMuted: {
        type: OptionType.BOOLEAN,
        description: "Hide message previews and timestamps for muted DMs and group chats.",
        default: false,
    },
});

definePlugin({
    name: "MessagePeek",
    description: "Shows the last message preview and timestamp in the Direct Messages list.",
    tags: ["Appearance", "Chat"],
    authors: [Devs.prism, EquicordDevs.justjxke],
    settings,
});
