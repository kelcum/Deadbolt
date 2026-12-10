const { OptionType, definePlugin, definePluginSettings, audio } = equicord;

let running = false;

function applyScale(val?: number) {
    const raw = typeof val === "number" ? val : Number(settings.store.notificationVolume);
    const scale = Math.max(0, Math.min(2, (Number.isFinite(raw) ? raw : 100) / 100));
    audio.setVolumeScale(scale);
}

const settings = definePluginSettings({
    notificationVolume: {
        type: OptionType.SLIDER,
        description: "Notification volume",
        markers: [0, 25, 50, 75, 100],
        default: 100,
        onChange(v: number) {
            if (running) applyScale(v);
        },
    },
});

definePlugin({
    name: "NotificationVolume",
    description: "Save your ears and set a separate volume for notifications and in-app sounds",
    tags: ["Notifications", "Voice"],
    authors: [{ name: "philipbry", id: "554994003318276106" }],
    settings,

    start() {
        running = true;
        applyScale();
    },

    stop() {
        running = false;
        audio.clearRules();
    },
});
