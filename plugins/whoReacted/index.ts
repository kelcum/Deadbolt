import { Devs } from "../shared/constants";


const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    clickableAvatars: {
        description: "While this is enabled, clicking a reacting user's avatar will open their profile instead of adding the reaction",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "WhoReacted",
    description: "Renders the avatars of users who reacted to a message",
    tags: ["Reactions", "Chat", "Appearance"],
    authors: [Devs.Ven, Devs.KannaDev, Devs.newwares, Devs.paige],
    settings,
});
