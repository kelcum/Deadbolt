const { OptionType, definePlugin, definePluginSettings, audio } = equicord;

const SPOTIFY_AUDIO_RE = /^https?:\/\/(?:[^/]+\.)?(?:spotify\.com|scdn\.co|spotifycdn\.com)(?:\/|$)/i;
let removeProcessor: (() => void) | null = null;

const settings = definePluginSettings({
    volume: {
        type: OptionType.SLIDER,
        description: "The volume % to set for spotify embeds. Anything above 10% is veeeery loud",
        markers: [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
        default: 10,
    },
});

definePlugin({
    name: "FixSpotifyEmbeds",
    description: "Fixes spotify embeds being incredibly loud by letting you customise the volume",
    tags: ["Media", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,

    start() {
        removeProcessor = audio.registerProcessor("fix-spotify-embeds", input => {
            if (!SPOTIFY_AUDIO_RE.test(input.url)) return;
            const volume = Math.max(0, Math.min(1, Number(settings.store.volume ?? 10) / 100));
            return { volume };
        });
    },

    stop() {
        removeProcessor?.();
        removeProcessor = null;
    },
});
