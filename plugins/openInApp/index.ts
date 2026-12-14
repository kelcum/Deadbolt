
const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    spotify: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Open Spotify links in the Spotify app",
    },
    steam: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Open Steam links in the Steam app",
    },
    epic: { type: OptionType.BOOLEAN, default: true, description: "Open Epic Games links in the Epic Games Launcher" },
    tidal: { type: OptionType.BOOLEAN, default: true, description: "Open Tidal links in the Tidal app" },
    itunes: { displayName: "iTunes", type: OptionType.BOOLEAN, default: true, description: "Open Apple Music links in the iTunes app" },
    vrcx: { type: OptionType.BOOLEAN, default: true, description: "Open VRChat links in the VRCX app" },
    telegram: { type: OptionType.BOOLEAN, default: true, description: "Open Telegram links in the Telegram app" },
});

definePlugin({
    name: "OpenInApp",
    description: "Open links in their respective apps instead of your browser",
    tags: ["Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Chloe", id: "1084592643784331324" },
    ],
    settings,
});
