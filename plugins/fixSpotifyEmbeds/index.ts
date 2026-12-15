import { Devs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const SPOTIFY_AUDIO_RE = /^https?:\/\/(?:[^/]+\.)?(?:spotify\.com|scdn\.co|spotifycdn\.com)(?:\/|$)/i;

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
    authors: [Devs.Ven],
    settings,

    audioProcessor(data) {
        if (SPOTIFY_AUDIO_RE.test(data.audio)) data.volume = Number(settings.store.volume ?? 10);
    },
});
