const { OptionType, definePlugin, definePluginSettings, native, audio, messages } = equicord;

const BASE_URL = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/keyboardSounds";
const TYPING_URL_RE = /^\/channels\/\d+\/typing(?:\?|$)/;
const DELETE_MSG_URL_RE = /^\/channels\/\d+\/messages\/\d+(?:\?|$)/;

type PackName = "operagx" | "osu";
type SoundCategory = "others" | "backspaces" | "enters" | "caps" | "arrows";

interface PackDef {
    others: readonly string[];
    backspaces: readonly string[];
    caps?: readonly string[];
    enters?: readonly string[];
    arrows?: readonly string[];
}

const packs: Record<PackName, PackDef> = {
    operagx: {
        others: ["click1.wav", "click2.wav", "click3.wav"],
        backspaces: ["backspace.wav"],
    },
    osu: {
        others: ["key-press-1.mp3", "key-press-2.mp3", "key-press-3.mp3", "key-press-4.mp3"],
        backspaces: ["key-delete.mp3"],
        caps: ["key-caps.mp3"],
        enters: ["key-confirm.mp3"],
        arrows: ["key-movement.mp3"],
    },
};

let activeVolume = 100;
let activePack: PackName = "operagx";
let activeSounds: Record<SoundCategory, string[]> = {
    others: [],
    backspaces: [],
    enters: [],
    caps: [],
    arrows: [],
};

function clearSounds(): void {
    activeSounds = { others: [], backspaces: [], enters: [], caps: [], arrows: [] };
}

function assignSounds(volume: number, packName: PackName): void {
    clearSounds();
    activeVolume = Math.max(0, Math.min(100, Number(volume) || 0));
    activePack = packName === "osu" ? "osu" : "operagx";
    const pack = packs[activePack];
    for (const cat of ["others", "backspaces", "enters", "caps", "arrows"] as const) {
        const files = pack[cat];
        if (files?.length) {
            activeSounds[cat] = files.map(f => `${BASE_URL}/${activePack}/${f}`);
        }
    }
}

function playSound(category: SoundCategory = "others"): void {
    const vol = Math.max(0, Math.min(100, Number(settings.store.volume) || 0)) / 100;
    if (!vol) return;
    if (!activeSounds.others.length) {
        assignSounds(settings.store.volume, settings.store.soundPack);
    }
    const urls = activeSounds[category].length ? activeSounds[category] : activeSounds.others;
    if (!urls.length) return;
    const url = urls[Math.floor(Math.random() * urls.length)];
    const resolved = audio.resolve(url, { volume: vol });
    native.playAudio?.(resolved.url, resolved.volume);
}

const settings = definePluginSettings({
    volume: {
        description: "Volume of the keyboard sounds.",
        type: OptionType.SLIDER,
        markers: [0, 25, 50, 75, 100],
        default: 100,
        onChange(value) {
            assignSounds(value, settings.store.soundPack);
        },
    },
    soundPack: {
        description: "Sound pack to use.",
        type: OptionType.SELECT,
        options: [
            { label: "OperaGX", value: "operagx" as PackName, default: true },
            { label: "osu!", value: "osu" as PackName },
        ],
        onChange(value) {
            assignSounds(settings.store.volume, value === "osu" ? "osu" : "operagx");
        },
    },
});

definePlugin({
    name: "KeyboardSounds",
    description: "Adds OperaGX or osu! sound effects when typing on your keyboard.",
    tags: ["Fun"],
    authors: [
        { name: "HypedDomi", id: "354191516979429376" },
        { name: "Etorix", id: "94597845868355584" },
    ],
    settings,

    start() {
        assignSounds(settings.store.volume, settings.store.soundPack);
    },

    stop() {
        clearSounds();
        activeVolume = 100;
    },

    onBeforeMessageSend() {
        playSound("enters");
    },

    onBeforeMessageEdit() {
        playSound("others");
    },

    onBeforeRestRequest(req) {
        if (req.method === "POST" && TYPING_URL_RE.test(req.url)) {
            playSound("others");
        } else if (req.method === "DELETE" && DELETE_MSG_URL_RE.test(req.url)) {
            playSound("backspaces");
        }
    },

    commands: [
        {
            name: "keyboardsound",
            description: "Preview a sound from the active KeyboardSounds pack",
            usage: "/keyboardsound [others|backspaces|enters|caps|arrows]",
            execute(ctx) {
                const arg = (ctx.args[0] || "others").toLowerCase();
                const cat: SoundCategory =
                    arg === "backspaces" || arg === "enters" || arg === "caps" || arg === "arrows"
                        ? arg
                        : "others";
                playSound(cat);
                messages.sendBotMessage(ctx.channelId, `Played ${activePack} keyboard sound (${cat}, volume ${activeVolume}%).`);
                return { cancel: true };
            },
        },
    ],
});
