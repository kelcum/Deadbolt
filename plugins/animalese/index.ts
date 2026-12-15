import { playAudio } from "@api/AudioPlayer";
import { definePluginSettings } from "@api/Settings";
import { SelectedChannelStore, UserStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const BASE_URL = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/animalese";
const URL_PATTERN = /https?:\/\/[^\s]+/;

const settings = definePluginSettings({
    volume: {
        type: OptionType.SLIDER,
        description: "Volume of the animalese sound",
        default: 0.5,
        markers: [0, 0.1, 0.25, 0.5, 0.6, 0.75, 1],
        stickToMarkers: false,
    },
    speed: {
        type: OptionType.SLIDER,
        description: "Speed of the animalese sound",
        default: 1,
        markers: [0.5, 0.75, 1, 1.25, 1.5],
        stickToMarkers: false,
    },
    pitch: {
        type: OptionType.SLIDER,
        description: "Pitch multiplier",
        default: 1,
        markers: [0.75, 0.8, 0.85, 1, 1.15, 1.25, 1.35, 1.5],
        stickToMarkers: false,
    },
    messageLengthLimit: {
        type: OptionType.NUMBER,
        description: "Maximum length of message to process",
        default: 50,
    },
    processOwnMessages: {
        type: OptionType.BOOLEAN,
        description: "Enable to yap your own messages too",
        default: true,
    },
    soundQuality: {
        type: OptionType.SELECT,
        description: "Quality of sound to use",
        options: [
            { label: "High", value: "high", default: true },
            { label: "Medium", value: "med" },
            { label: "Low", value: "low" },
            { label: "Lowest", value: "low" },
        ],
    },
});

const pendingTimers = new Set<number>();
let activeChannelId: string | null = null;

function clearPendingPlayback(): void {
    for (const id of pendingTimers) clearTimeout(id);
    pendingTimers.clear();
}

function parseAnimaleseSounds(text: string): string[] {
    const soundIndices: string[] = [];
    const lower = text.toLowerCase();

    for (let i = 0; i < lower.length; i++) {
        const char = lower[i];
        if (char === "s" && lower[i + 1] === "h") {
            soundIndices.push("sound27");
            i++;
        } else if (char === "t" && lower[i + 1] === "h") {
            soundIndices.push("sound28");
            i++;
        } else if (char === "h" && (lower[i - 1] === "s" || lower[i - 1] === "t")) {
            continue;
        } else if (char === "," || char === "?") {
            soundIndices.push("sound30");
        } else if (char === lower[i - 1]) {
            continue;
        } else if (/[a-z]/.test(char)) {
            const index = char.charCodeAt(0) - 96;
            soundIndices.push(`sound${String(index).padStart(2, "0")}`);
        }
    }

    return soundIndices;
}

definePlugin({
    name: "Animalese",
    description: "Plays animal crossing animalese for every message sent (they yap a lot)",
    tags: ["Customisation", "Fun"],
    authors: [EquicordDevs.ryanamay, EquicordDevs.Mocha],
    settings,

    start() {
        activeChannelId = null;
    },

    stop() {
        activeChannelId = null;
        clearPendingPlayback();
    },

    onBeforeMessageSend(channelId) {
        if (channelId) activeChannelId = channelId;
    },

    onBeforeMessageEdit(channelId) {
        if (channelId) activeChannelId = channelId;
    },

    onBeforeRestRequest(req) {
        if (req.method === "GET") {
            const match = req.url.match(/^\/channels\/([^/?#]+)\/messages(?:\?|$)/);
            if (match?.[1] && !/[?&]limit=1(?:&|$)/.test(req.url)) activeChannelId = match[1];
        } else if (req.method === "POST") {
            const match = req.url.match(/^\/channels\/([^/?#]+)\/(?:messages\/[^/?#]+\/ack|typing)(?:\?|$)/);
            if (match?.[1]) activeChannelId = match[1];
        }
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const channelId = typeof data?.channel_id === "string" ? data.channel_id : "";
            const currentChannelId =
                SelectedChannelStore.getChannelId() || activeChannelId;
            if (!channelId || !currentChannelId || channelId !== currentChannelId) return;

            const content = typeof data?.content === "string" ? data.content : "";
            if (!content || data?.author?.bot) return;
            if (URL_PATTERN.test(content)) return;

            const rawLimit = Number(settings.store.messageLengthLimit);
            const maxLength = Number.isFinite(rawLimit) ? rawLimit : 100;
            if (content.length > maxLength) return;

            const processOwn = settings.store.processOwnMessages ?? true;
            const me = UserStore.getCurrentUser()?.id;
            if (!processOwn && me && String(data?.author?.id ?? "") === String(me)) return;

            const rawVolume = Number(settings.store.volume);
            const volume = Number.isFinite(rawVolume) ? Math.min(1, Math.max(0, rawVolume)) : 0.5;
            if (volume <= 0) return;

            const sounds = parseAnimaleseSounds(content);
            if (!sounds.length) return;

            const quality = settings.store.soundQuality || "high";
            const rawSpeed = Number(settings.store.speed);
            const speed = Number.isFinite(rawSpeed) && rawSpeed > 0 ? rawSpeed : 1;
            const rawPitch = Number(settings.store.pitch);
            const pitch = Number.isFinite(rawPitch) && rawPitch > 0 ? rawPitch : 1;
            const baseStepMs = Math.max(30, Math.round(90 / (speed * (0.85 + 0.15 * pitch))));
            const isQuestion = content.trim().endsWith("?");

            clearPendingPlayback();
            playAudio(`${BASE_URL}/${quality}/${sounds[0]}.wav`, { volume: volume * 100 });

            let elapsedMs = 0;
            for (let i = 1; i < sounds.length; i++) {
                const sound = sounds[i];
                const step = isQuestion && i >= sounds.length * 0.8 ? Math.max(25, Math.round(baseStepMs * 0.9)) : baseStepMs;
                elapsedMs += step;
                const timer = setTimeout(() => {
                    pendingTimers.delete(timer);
                    playAudio(`${BASE_URL}/${quality}/${sound}.wav`, { volume: volume * 100 });
                }, elapsedMs);
                pendingTimers.add(timer);
            }
        },
    },
});
