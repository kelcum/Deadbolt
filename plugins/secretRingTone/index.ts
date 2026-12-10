const { OptionType, definePlugin, definePluginSettings, audio } = equicord;

const REGULAR_RINGTONE_RE = /(^|\/)call_ringing(\.[a-z0-9]+(?:[?#].*)?)?$/i;
const SECRET_BEAT_URL = "https://cdn.discordapp.com/assets/b9411af07f154a6fef543e7e442e4da9.mp3";
const SECRET_SNOW_URL = "https://cdn.discordapp.com/assets/c6e92752668dde4eee5923d70441579f.mp3";

let unregisterProcessor: (() => void) | null = null;
let active = false;

function pickSecretRingtone(): string {
    if (settings.store.onlySnow) return "call_ringing_snow_halation";
    return Math.random() < 0.5 ? "call_ringing_beat" : "call_ringing_snow_halation";
}

function applyNativeRewrite(): void {
    audio.clearRules();
    const url = settings.store.onlySnow
        ? SECRET_SNOW_URL
        : (Math.random() < 0.5 ? SECRET_BEAT_URL : SECRET_SNOW_URL);
    audio.setUrlRewrite("/call_ringing.", url);
}

function rewriteRingtone(input: { url: string; volume: number; speed: number; }) {
    if (!REGULAR_RINGTONE_RE.test(input.url)) return;
    const replacement = pickSecretRingtone();
    return { url: input.url.replace(REGULAR_RINGTONE_RE, (_m, prefix: string, ext?: string) => `${prefix}${replacement}${ext ?? ""}`) };
}

const settings = definePluginSettings({
    onlySnow: {
        type: OptionType.BOOLEAN,
        description: "Only play the Snow Halation Theme",
        default: false,
        restartNeeded: true,
        onChange() {
            if (active) applyNativeRewrite();
        },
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

    start() {
        active = true;
        unregisterProcessor = audio.registerProcessor("secret-ringtone", rewriteRingtone);
        applyNativeRewrite();
    },

    stop() {
        active = false;
        unregisterProcessor?.();
        unregisterProcessor = null;
        audio.clearRules();
    },
});
