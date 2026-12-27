import { refreshMessageAccessories } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showAtSymbol: {
        displayName: "Show @ Symbol",
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Show the @ symbol on user mentions.",
        default: true,
    },
});

definePlugin({
    name: "MentionAvatars",
    description: "Shows avatars and role icons for mentions.",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.Ven, Devs.SerStars],
    isVencord: true,
    settings,

    start: refreshMessageAccessories,
    stop: refreshMessageAccessories,
});
