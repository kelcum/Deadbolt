import { EquicordDevs } from "../shared/constants";


const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    hideToggle: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Hide the Table/Raw toggle and always show rendered tables.",
    },
});

definePlugin({
    name: "MarkdownTables",
    description: "Render GitHub-style markdown tables in Discord messages.",
    tags: ["Chat", "Appearance"],
    authors: [EquicordDevs.yafyx],
    settings,
});
