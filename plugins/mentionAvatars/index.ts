import { refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { addMentionAccessory } from "@utils/mentionAccessory";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    mentionsBelow: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "List the avatars and names of tagged people and roles below the message. Discord Phoenix can't show them inside the tag yet.",
        onChange: () => refreshMessageAccessories(),
    },
    showAtSymbol: {
        displayName: "Show @ Symbol",
        type: OptionType.BOOLEAN,
        description: "Show the @ symbol on user mentions.",
        default: true,
        onChange: () => refreshMessageAccessories(),
    },
});

definePlugin({
    name: "MentionAvatars",
    description: "Shows avatars and role icons for mentions.",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.Ven, Devs.SerStars],
    isVencord: true,
    settings,

    start() {
        addMentionAccessory("MentionAvatars");
    },

    stop() {
        removeMessageAccessory("MentionAvatars");
    },
});
