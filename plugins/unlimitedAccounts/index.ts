import { Devs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    maxAccounts: {
        description: "Number of accounts that can be added, or 0 for no limit",
        default: 0,
        type: OptionType.NUMBER,
        restartNeeded: true,
    },
});

definePlugin({
    name: "UnlimitedAccounts",
    description: "Increases the amount of accounts you can add.",
    tags: ["Utility"],
    authors: [Devs.thororen],
    settings,
});
