const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    notificationVolume: {
        type: OptionType.SLIDER,
        description: "Notification volume",
        markers: [0, 25, 50, 75, 100],
        default: 100,
    },
});

definePlugin({
    name: "NotificationVolume",
    description: "Save your ears and set a separate volume for notifications and in-app sounds",
    tags: ["Notifications", "Voice"],
    authors: [{ name: "philipbry", id: "554994003318276106" }],
    settings,

    audioProcessor(data) {
        data.volume *= settings.store.notificationVolume / 100;
    },
});
