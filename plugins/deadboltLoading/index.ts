import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    replaceScreen: {
        description: "Fully cover Discord's connecting screen with an animated Deadbolt splash",
        type: OptionType.BOOLEAN,
        default: true,
    },
    keepDiscordQuotes: {
        description: "Also keep Discord's own loading quotes in the rotation",
        type: OptionType.BOOLEAN,
        default: false,
    },
    showTips: {
        description: "Mix tips about Deadbolt's features in with the loading quotes",
        type: OptionType.BOOLEAN,
        default: true,
    },
    extraQuotes: {
        description: "Your own extra loading quotes, one per line",
        type: OptionType.STRING,
        default: "",
        multiline: true,
    },
});

definePlugin({
    name: "DeadboltLoading",
    description: "Replaces Discord's connecting screen with a full, animated Deadbolt splash (crest + Deadbolt-themed quotes).",
    tags: ["Appearance", "Customisation"],
    authors: [DeadboltDevs.K3],
    settings,
});
