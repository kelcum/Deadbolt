import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, native, styles, ui, audio } = equicord;

const STYLE_ID = "better-audio-player-style";
const MENU_ID = "vc-better-audio-player-play";
const ALLOWED_HOSTS = new Set(["cdn.discordapp.com", "media.discordapp.net"]);
const MAX_FILE_SIZE = 12e6;
const AUDIO_EXT_RE = /\.(?:mp3|wav|ogg|oga|flac|m4a|aac|opus|webm)$/i;

const VISUALIZER_CSS = `.vc-better-audio-player-canvas {
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
    pointer-events: none;
    z-index: 1;
    border: none;
    border-radius: inherit;
}`;

let normalizing = false;
let activePlayer: ReturnType<typeof audio.createPlayer> | null = null;
let activeUrl = "";

function stopActivePlayer(): void {
    if (activePlayer) {
        try {
            activePlayer.stop();
            activePlayer.delete();
        } catch {
            // Ignore audio cleanup errors
        }
        activePlayer = null;
        activeUrl = "";
    }
}

function isAllowedAudioAttachment(att: Record<string, any>): boolean {
    if (!att || typeof att.url !== "string" || !att.url) return false;
    try {
        const parsed = new URL(att.url);
        if (parsed.protocol !== "https:" || !ALLOWED_HOSTS.has(parsed.hostname)) return false;
    } catch {
        return false;
    }
    const contentType = typeof att.content_type === "string" ? att.content_type.toLowerCase() : "";
    const filename = typeof att.filename === "string" ? att.filename : "";
    return contentType.startsWith("audio/") || AUDIO_EXT_RE.test(filename);
}

function parseHexToRgb(raw: string): [number, number, number] | null {
    const clean = raw.trim().replace(/^#/, "");
    if (/^[0-9a-f]{3}$/i.test(clean)) {
        return [
            parseInt(clean[0] + clean[0], 16),
            parseInt(clean[1] + clean[1], 16),
            parseInt(clean[2] + clean[2], 16),
        ];
    }
    if (/^[0-9a-f]{6}$/i.test(clean)) {
        return [
            parseInt(clean.slice(0, 2), 16),
            parseInt(clean.slice(2, 4), 16),
            parseInt(clean.slice(4, 6), 16),
        ];
    }
    return null;
}

function validateColor(value: string, key: "oscilloscopeColor" | "spectrographColor", fallback: string): void {
    if (normalizing) return;
    const trimmed = String(value ?? "").trim();
    const rgbMatch = trimmed.match(/^(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})$/);
    if (rgbMatch) {
        const nums = [Number(rgbMatch[1]), Number(rgbMatch[2]), Number(rgbMatch[3])];
        if (nums.every(n => n >= 0 && n <= 255)) return;
    }

    const fromHex = parseHexToRgb(trimmed);
    if (fromHex) {
        normalizing = true;
        try {
            settings.store[key] = `${fromHex[0]}, ${fromHex[1]}, ${fromHex[2]}`;
        } finally {
            normalizing = false;
        }
        return;
    }

    native.showToast?.(`Invalid color format for ${key}, use "R, G, B" or "#RRGGBB"`, "critical");
    normalizing = true;
    try {
        settings.store[key] = fallback;
    } finally {
        normalizing = false;
    }
}

const settings = definePluginSettings({
    oscilloscope: {
        type: OptionType.BOOLEAN,
        description: "Enable oscilloscope visualizer.",
        default: true,
    },
    spectrograph: {
        type: OptionType.BOOLEAN,
        description: "Enable spectrograph visualizer.",
        default: true,
    },
    oscilloscopeSolidColor: {
        type: OptionType.BOOLEAN,
        description: "Use a solid color for the oscilloscope.",
        default: false,
    },
    oscilloscopeColor: {
        type: OptionType.STRING,
        description: "Color for the oscilloscope (R, G, B or #hex).",
        default: "255, 255, 255",
        onChange: value => validateColor(value, "oscilloscopeColor", "255, 255, 255"),
    },
    spectrographSolidColor: {
        type: OptionType.BOOLEAN,
        description: "Use a solid color for the spectrograph.",
        default: false,
    },
    spectrographColor: {
        type: OptionType.STRING,
        description: "Color for the spectrograph (R, G, B or #hex).",
        default: "33, 150, 243",
        onChange: value => validateColor(value, "spectrographColor", "33, 150, 243"),
    },
});

let removeStyle: (() => void) | null = null;
let removeMenu: (() => void) | null = null;

definePlugin({
    name: "BetterAudioPlayer",
    description: "Adds a spectrograph and oscilloscope visualizer to audio attachment players.",
    tags: ["Appearance", "Media", "Voice"],
    authors: [{ name: "creations", id: "209830981060788225" }],
    settings,

    start() {
        removeStyle = styles.register(STYLE_ID, VISUALIZER_CSS);
        removeMenu = ui.contextMenus.add("message", {
            id: MENU_ID,
            icon: "icons/Music.svg",
            label: "Play / Stop Audio Attachment",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const attachments: any[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
                const audioAtt = attachments.find(isAllowedAudioAttachment);
                if (!audioAtt) {
                    if (activePlayer) {
                        stopActivePlayer();
                        native.showToast?.("Stopped audio playback.", "info");
                    } else {
                        native.showToast?.("No audio attachment found on this message.", "info");
                    }
                    return;
                }
                if (typeof audioAtt.size === "number" && audioAtt.size > MAX_FILE_SIZE) {
                    native.showToast?.("Audio attachment exceeds the 12 MB visualizer limit.", "warning");
                    return;
                }
                if (activePlayer && activeUrl === audioAtt.url && activePlayer.isPlaying()) {
                    stopActivePlayer();
                    native.showToast?.(`Stopped ${audioAtt.filename || "audio"}.`, "info");
                    return;
                }
                stopActivePlayer();
                try {
                    activePlayer = audio.createPlayer(audioAtt.url, { volume: 1 });
                    activeUrl = audioAtt.url;
                    activePlayer.play();
                    const modes = [
                        settings.store.oscilloscope ? `Oscilloscope (${settings.store.oscilloscopeColor})` : null,
                        settings.store.spectrograph ? `Spectrograph (${settings.store.spectrographColor})` : null,
                    ].filter(Boolean);
                    native.showToast?.(
                        `Playing ${audioAtt.filename || "audio"}${modes.length ? ` — ${modes.join(", ")}` : ""}`,
                        "info",
                    );
                } catch {
                    stopActivePlayer();
                    native.showToast?.("Failed to play audio attachment.", "danger");
                }
            },
        });
    },

    stop() {
        stopActivePlayer();
        removeMenu?.();
        removeMenu = null;
        removeStyle?.();
        removeStyle = null;
    },
});
