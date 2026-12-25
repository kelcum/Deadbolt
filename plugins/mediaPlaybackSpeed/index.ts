import { AudioType, createAudioPlayer, type AudioPlayerInterface } from "@api/AudioPlayer";
import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

function isVideoUrl(url: string): boolean {
    return /\.(?:mp4|webm|mov|mkv)(?:\?|$)/i.test(url);
}

const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.25, 2.5, 2.75, 3, 3.25, 3.5] as const;

const settings = definePluginSettings({
    defaultVoiceMessageSpeed: {
        type: OptionType.SLIDER,
        default: 1,
        description: "Voice messages",
        markers: SPEEDS,
        onChange: () => refreshMessageAccessories(),
    },
    defaultVideoSpeed: {
        type: OptionType.SLIDER,
        default: 1,
        description: "Videos",
        markers: SPEEDS,
    },
    defaultAudioSpeed: {
        type: OptionType.SLIDER,
        default: 1,
        description: "Audios",
        markers: SPEEDS,
        onChange: () => refreshMessageAccessories(),
    },
});

const rates = new Map<string, number>();
let current: { id: string; messageId: string; player: AudioPlayerInterface; paused: boolean } | undefined;

function audioAttachment(file: Record<string, any>): boolean {
    return typeof file?.id === "string" && /^\d+$/.test(file.id)
        && typeof file.url === "string"
        && /^https:\/\/(?:cdn\.discordapp\.com|media\.discordapp\.net)\/attachments\/\d+\/\d+\//.test(file.url)
        && (/^audio\//.test(file.content_type ?? "") || /\.(?:ogg|opus|mp3|wav|flac|m4a|aac)(?:\?|$)/i.test(file.url));
}

function speed(file: Record<string, any>): number {
    if (current && current.id === file.id) return current.player.speed;
    return rates.get(file.id) ?? (file.waveform || isVoiceMessageUrl(file.url)
        ? settings.store.defaultVoiceMessageSpeed : settings.store.defaultAudioSpeed);
}

function isVoiceMessageUrl(url: string): boolean {
    return /voice-message\.(?:ogg|opus|mp3|wav)/i.test(url) || /\/voice-messages\//i.test(url);
}

definePlugin({
    name: "MediaPlaybackSpeed",
    description: "Allows changing the (default) playback speed of media embeds",
    tags: ["Chat", "Media"],
    authors: [Devs.D3SOX],
    settings,

    audioProcessor(data) {
        if (data.type !== AudioType.URL || data.speed !== 1 || current?.player.audio === data.audio) return;
        const target = isVoiceMessageUrl(data.audio)
            ? settings.store.defaultVoiceMessageSpeed
            : isVideoUrl(data.audio)
                ? settings.store.defaultVideoSpeed
                : settings.store.defaultAudioSpeed;
        if (typeof target === "number" && target > 0) data.speed = target;
    },

    start() {
        addMessageAccessory("MediaPlaybackSpeed", ({ message }) => {
            if (!Array.isArray(message.attachments)) return null;
            const files = message.attachments.filter(audioAttachment);
            const nodes: Equicord.UiNode[] = [];
            for (const file of files) {
                const active = current?.id === file.id && !current?.paused;
                const rate = speed(file);
                const children: Equicord.UiNode[] = [];
                if (files.length > 1) children.push({ type: "text", text: file.filename, size: 12 });
                children.push(
                    { type: "button", id: "play-" + file.id, label: active ? "Pause" : "Play", action: "play:" + file.id, size: "small" },
                    { type: "button", id: "slower-" + file.id, label: "-", action: "slower:" + file.id, disabled: rate <= SPEEDS[0], size: "small" },
                    { type: "text", text: rate + "x", weight: 600 },
                    { type: "button", id: "faster-" + file.id, label: "+", action: "faster:" + file.id, disabled: rate >= SPEEDS[SPEEDS.length - 1], size: "small" },
                );
                nodes.push({ type: "row", gap: 6, children });
            }
            return nodes;
        }, undefined, ({ action, channelId, messageId }) => {
            if (!action || !channelId || !messageId) return;
            const [command, id] = action.split(":");
            const files = MessageStore.getMessage(channelId, messageId)?.attachments;
            const file = Array.isArray(files) && files.find(item => item?.id === id && audioAttachment(item));
            if (!file) return;
            if (command === "slower" || command === "faster") {
                const rate = Math.max(0.25, Math.min(3.5, speed(file) + (command === "slower" ? -0.25 : 0.25)));
                if (rates.size >= 512) rates.delete(rates.keys().next().value!);
                rates.set(id, rate);
                if (current?.id === id) current.player.speed = rate;
            } else if (command === "play") {
                if (current?.id === id) {
                    current.paused = !current.paused;
                    if (current.paused) current.player.pause();
                    else current.player.play();
                } else {
                    if (current) {
                        current.player.delete();
                        refreshMessageAccessories(current.messageId);
                    }
                    const finished = () => {
                        if (current?.player !== player) return;
                        current = undefined;
                        refreshMessageAccessories(messageId);
                    };
                    const player = createAudioPlayer(file.url, {
                        speed: speed(file),
                        onEnded: finished,
                        onError() {
                            finished();
                            showToast?.("Could not play the audio attachment.", "danger");
                        },
                    });
                    current = { id, messageId, player, paused: false };
                    player.play();
                }
            }
            refreshMessageAccessories(messageId);
        });
    },

    stop() {
        removeMessageAccessory("MediaPlaybackSpeed");
        current?.player.delete();
        current = undefined;
        rates.clear();
    },
});
