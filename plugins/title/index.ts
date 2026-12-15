import { Devs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    title: {
        type: OptionType.STRING,
        default: "Equicord",
        description: "Window title prefix",
    },
});

definePlugin({
    name: "Title",
    description: "Replaces the window title prefix",
    tags: ["Customisation"],
    authors: [Devs.Kyuuhachi],
    settings,
});
