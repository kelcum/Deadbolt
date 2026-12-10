import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, audio, ui, native, messages, styles } = equicord;

const STYLE_ID = "media-playback-speed";
const STYLE_CSS = `
.vc-media-playback-speed-icon {
    background-color: transparent;
    height: 100%;
    z-index: 2;
    line-height: 0;
    color: var(--interactive-text-default);
}
.vc-media-playback-speed-icon:hover {
    color: var(--interactive-text-hover);
}
`;

let activePlayer: ReturnType<typeof audio.createPlayer> | null = null;

function stopActivePlayer() {
    if (!activePlayer) return;
    try {
        activePlayer.stop();
        activePlayer.delete();
    } catch { }
    activePlayer = null;
}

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
    },
});

const cleanups: (() => void)[] = [];

function isVoiceMessageUrl(url: string): boolean {
    return /voice-message\.(?:ogg|opus|mp3|wav)/i.test(url) || /\/voice-messages\//i.test(url);
}

function getAttachmentMediaKind(att: Record<string, any>, messageFlags: number): "voice" | "audio" | "video" | null {
    const ct = String(att?.content_type ?? "").toLowerCase();
    const name = String(att?.filename ?? att?.url ?? "").toLowerCase();
    if ((messageFlags & 8192) !== 0 || isVoiceMessageUrl(name)) return "voice";
    if (ct.startsWith("audio/") || /\.(?:mp3|ogg|wav|flac|m4a|opus)(?:\?|$)/i.test(name)) return "audio";
    if (ct.startsWith("video/") || /\.(?:mp4|webm|mov|mkv)(?:\?|$)/i.test(name)) return "video";
    return null;
}

definePlugin({
    name: "MediaPlaybackSpeed",
    description: "Allows changing the (default) playback speed of media embeds",
    tags: ["Chat", "Media"],
    authors: [{ name: "D3SOX", id: "201052085641281538" }],
    settings,

    start() {
        cleanups.push(
            styles.register(STYLE_ID, STYLE_CSS),
            audio.registerProcessor("media-playback-speed", input => {
                if (input.speed !== 1) return;
                const target = isVoiceMessageUrl(input.url)
                    ? settings.store.defaultVoiceMessageSpeed
                    : isVideoUrl(input.url)
                        ? settings.store.defaultVideoSpeed
                        : settings.store.defaultAudioSpeed;
                if (typeof target === "number" && target > 0 && target !== 1) {
                    return { speed: target };
                }
            }),
            ui.contextMenus.add("message", {
                id: "vc-playback-speed",
                icon: "icons/Speedometer.svg",
                label: "Play Audio at Configured Speed",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const flags = Number(msg?.flags) || 0;
                    const attachments: Record<string, any>[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
                    const audioAtt = attachments.find(a => {
                        const kind = getAttachmentMediaKind(a, flags);
                        return kind === "voice" || kind === "audio";
                    });
                    if (!audioAtt?.url) {
                        native.showToast?.("No audio or voice message attachment found on this message.", "info");
                        return;
                    }
                    const kind = getAttachmentMediaKind(audioAtt, flags);
                    const speed = kind === "voice"
                        ? settings.store.defaultVoiceMessageSpeed
                        : settings.store.defaultAudioSpeed;
                    stopActivePlayer();
                    activePlayer = audio.createPlayer(String(audioAtt.url), { speed });
                    activePlayer.play();
                    native.showToast?.(`Playing ${kind === "voice" ? "voice message" : "audio"} at ${speed}x speed.`, "info");
                },
            }),
        );
    },

    stop() {
        stopActivePlayer();
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "playbackspeed",
            description: "Inspect or update default playback speeds (voice/audio/video)",
            usage: "/playbackspeed [voice|audio|video] [0.25..3.5]",
            execute(ctx) {
                const target = (ctx.args[0] || "").toLowerCase();
                const rawSpeed = Number(ctx.args[1]);
                if (!target) {
                    messages.sendBotMessage(
                        ctx.channelId,
                        `Playback speeds — Voice: ${settings.store.defaultVoiceMessageSpeed}x, Audio: ${settings.store.defaultAudioSpeed}x, Video: ${settings.store.defaultVideoSpeed}x`,
                    );
                    return { cancel: true };
                }
                if (!SPEEDS.includes(rawSpeed as (typeof SPEEDS)[number])) {
                    messages.sendBotMessage(ctx.channelId, `Valid speeds: ${SPEEDS.join(", ")}`);
                    return { cancel: true };
                }
                if (target === "voice") settings.store.defaultVoiceMessageSpeed = rawSpeed;
                else if (target === "audio") settings.store.defaultAudioSpeed = rawSpeed;
                else if (target === "video") settings.store.defaultVideoSpeed = rawSpeed;
                else {
                    messages.sendBotMessage(ctx.channelId, "Usage: /playbackspeed [voice|audio|video] [0.25..3.5]");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Set default ${target} playback speed to ${rawSpeed}x.`);
                return { cancel: true };
            },
        },
    ],
});
