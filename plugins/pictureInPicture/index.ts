import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    loop: {
        hidden: true,
        description: "Whether to make the PiP video loop or not",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: false,
    },
});

definePlugin({
    name: "PictureInPicture",
    description: "Keeps media playing in a floating player when you scroll away or switch channels.",
    tags: ["Media", "Utility"],
    authors: [Devs.Lumap],
    isVencord: true,
    settings,
});
