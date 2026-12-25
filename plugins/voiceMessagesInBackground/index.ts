import { createAudioPlayer } from "@api/AudioPlayer";
import { addChannelToolbarButton, updateHeaderBarButton } from "@api/HeaderBar";
import { ChannelStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { openChannel, showToast } from "@utils/native";
import definePlugin from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const IS_VOICE_MESSAGE = 1 << 13;

interface VoiceAttachmentMeta {
    url: string;
    durationSecs: number;
    channelId?: string;
}

interface ActiveBackgroundVoice {
    url: string;
    channelId?: string;
    durationSecs: number;
    positionSecs: number;
    updatedAt: number;
    speed: number;
    paused: boolean;
    player: Equicord.AudioPlayer;
}

let pluginRunning = false;
let voicePlaybackSpeed = 1;
let active: ActiveBackgroundVoice | null = null;
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];
const BUTTON = "VoiceMessagesInBackground";
let expanded = false;
let removeButton: (() => void) | undefined;
let timer: number | undefined;
let request = 0;

function formatSecs(seconds: number): string {
    const clamped = Math.max(0, Math.floor(seconds));
    const mins = Math.floor(clamped / 60);
    const secs = clamped % 60;
    return `${mins}:${secs < 10 ? "0" : ""}${secs}`;
}

function currentPosition(state: ActiveBackgroundVoice): number {
    if (state.paused) return state.positionSecs;
    const elapsed = ((Date.now() - state.updatedAt) / 1000) * state.speed;
    const pos = state.positionSecs + elapsed;
    return state.durationSecs > 0 ? Math.min(pos, state.durationSecs) : pos;
}

function findVoiceMeta(msg: Record<string, any> | undefined, fallbackChannelId?: string): VoiceAttachmentMeta | null {
    if (!msg || !Array.isArray(msg.attachments)) return null;
    const att = msg.attachments.find((a: any) =>
        String(a?.content_type ?? "").startsWith("audio/") ||
        Boolean(a?.waveform) ||
        Boolean(a?.duration_secs) ||
        (Number(msg.flags ?? 0) & IS_VOICE_MESSAGE) !== 0);
    if (typeof att?.url !== "string") return null;
    const dur = Number(att.duration_secs);
    return {
        url: att.url,
        durationSecs: Number.isFinite(dur) && dur > 0 ? dur : 0,
        channelId: typeof msg.channel_id === "string" ? msg.channel_id : fallbackChannelId,
    };
}

function stopPlayback(): void {
    clearInterval(timer);
    timer = undefined;
    removeButton?.();
    removeButton = undefined;
    expanded = false;
    const previous = active;
    active = null;
    previous?.player.delete();
}

function renderPlayer() {
    if (!active) return;
    const { paused, channelId, durationSecs, speed } = active;
    const channel = channelId && ChannelStore.getChannel(channelId);
    const title = channel && channel.name ? "#" + channel.name : "Direct message";
    const position = currentPosition(active);
    const time = formatSecs(position) + (durationSecs > 0 ? " / " + formatSecs(durationSecs) : "");
    const children: Equicord.UiNode[] = [
        { type: "button", id: "source", label: title, action: "source", disabled: !channelId, size: "small" },
        { type: "text", text: time, color: "muted" },
    ];
    if (durationSecs > 0) children.push({
        type: "slider", id: "position", action: "seek", value: Math.round(position * 10) / 10,
        markers: [0, durationSecs], stickToMarkers: false,
    });
    children.push({
        type: "row", gap: 4, children: [
            { type: "button", id: "toggle", action: "toggle", label: paused ? "Resume" : "Pause", size: "small" },
            { type: "button", id: "speed", action: "speed", label: speed + "x", size: "small" },
            { type: "button", id: "stop", action: "stop", label: "Stop", size: "small" },
        ],
    });
    updateHeaderBarButton(BUTTON, {
        icon: paused ? "icons/Play.svg" : "icons/Waveform.svg", active: expanded,
        tooltip: title + " · " + time + " · " + speed + "x",
        popout: expanded ? { type: "stack", gap: 6, children } : null,
    });
}

function control({ action, value }: Equicord.UiClickEvent) {
    if (!active) return;
    if (action === "stop") return stopPlayback();
    if (action === "source") {
        if (active.channelId) openChannel?.(active.channelId, ChannelStore.getChannel(active.channelId)?.guild_id);
        return;
    }
    active.positionSecs = currentPosition(active);
    active.updatedAt = Date.now();
    if (action === "toggle") {
        if (active.paused) active.player.play();
        else active.player.pause();
        active.paused = !active.paused;
    } else if (action === "speed") {
        voicePlaybackSpeed = SPEEDS[(SPEEDS.indexOf(active.speed) + 1) % SPEEDS.length];
        active.player.speed = active.speed = voicePlaybackSpeed;
    } else if (action === "seek" && Number.isFinite(Number(value)) && active.durationSecs > 0) {
        active.positionSecs = Math.max(0, Math.min(active.durationSecs, Number(value)));
        active.player.seek(active.positionSecs);
    } else if (!action) {
        expanded = !expanded;
    }
    renderPlayer();
}

function startPlayback(meta: VoiceAttachmentMeta): void {
    stopPlayback();
    const player = createAudioPlayer(meta.url, {
        speed: voicePlaybackSpeed,
        persistent: true,
        onEnded() {
            if (active?.player === player) stopPlayback();
        },
        onError() {
            if (active?.player !== player) return;
            stopPlayback();
            showToast?.("Could not play the voice message.", "danger");
        },
    });
    const state = active = {
        ...meta, positionSecs: 0, updatedAt: Date.now(), paused: false, speed: voicePlaybackSpeed, player,
    };
    player.play();
    removeButton = addChannelToolbarButton(BUTTON, { icon: "icons/Waveform.svg", onClick: control }, 30);
    expanded = true;
    renderPlayer();
    void player.duration?.then(duration => {
        if (active !== state || !Number.isFinite(duration) || duration <= 0) return;
        state.durationSecs = duration;
        renderPlayer();
    }).catch(() => {});
    timer = setInterval(() => {
        if (active !== state || state.paused || !expanded) return;
        const before = state.updatedAt;
        void player.time?.then(time => {
            if (active !== state || state.updatedAt !== before || !Number.isFinite(time)) return;
            state.positionSecs = time;
            state.updatedAt = Date.now();
            renderPlayer();
        }).catch(() => {});
    }, 1000);
}

definePlugin({
    name: "VoiceMessagesInBackground",
    description: "Plays voice messages across chats with a mini player in the toolbar.",
    tags: ["Voice", "Media", "Chat"],
    authors: [EquicordDevs.ELJoOker],

    messagePopoverButton: {
        icon: "icons/Waveform.svg",
        render(message) {
            if (message.author && !findVoiceMeta(message)) return null;
            return {
                label: "Play Voice Message in Background",
                icon: "icons/Waveform.svg",
                async onClick(event) {
                    const id = ++request;
                    const msg = await getContextMessage(event);
                    if (!pluginRunning || request !== id) return;
                    const meta = findVoiceMeta(msg, event.channelId);
                    if (!meta) {
                        showToast?.("VoiceMessagesInBackground: no voice attachment on this message.", "info");
                        return;
                    }
                    startPlayback(meta);
                    showToast?.("Playing voice message in background", "success");
                },
            };
        },
    },

    start() {
        pluginRunning = true;
    },

    gateway: {
        READY() {
            request++;
            stopPlayback();
        },
    },

    stop() {
        request++;
        pluginRunning = false;
        stopPlayback();
        voicePlaybackSpeed = 1;
    },
});
