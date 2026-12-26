import { refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { addMentionAccessory } from "@utils/mentionAccessory";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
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
