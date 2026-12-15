import { Devs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    AutoCloseModal: {
        type: OptionType.BOOLEAN,
        description: "Auto close modal when done",
        default: true,
    },
});

definePlugin({
    name: "SekaiStickers",
    description: "Sekai Stickers built in discord originally from github.com/TheOriginalAyaka",
    tags: ["Chat", "Emotes"],
    authors: [Devs.MaiKokain],
    settings,
});
