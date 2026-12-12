const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    onlySnow: {
        type: OptionType.BOOLEAN,
        description: "Only play the Snow Halation Theme",
        default: false,
        restartNeeded: true,
    },
});

definePlugin({
    name: "SecretRingToneEnabler",
    description: "Always play the secret version of the discord ringtone (except during special ringtone events)",
    tags: ["Notifications", "Fun"],
    authors: [
        { name: "Andrew-DLO", id: "434135504792059917" },
        { name: "Fiery", id: "890228870559698955" },
        { name: "RamziAH", id: "1279957227612147747" },
    ],
    settings,

    audioProcessor(data) {
        if (data.audio !== "call_ringing") return;
        data.audio = settings.store.onlySnow || Math.random() < 0.5 ? "call_ringing_snow_halation" : "call_ringing_beat";
    },
});
