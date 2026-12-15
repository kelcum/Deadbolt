import { Devs, EquicordDevs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    showPanel: {
        description: "Show spectators under screenshare panel",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "WhosWatching",
    description: "Hover over the screenshare icon to view what users are watching your stream",
    tags: ["Activity"],
    authors: [EquicordDevs.Fres, Devs.thororen],
    settings,
});
