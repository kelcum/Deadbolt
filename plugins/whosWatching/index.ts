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
    authors: [
        { name: "fres", id: "843448897737064448" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,
});
