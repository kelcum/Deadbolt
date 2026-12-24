import { createAudioPlayer } from "@api/AudioPlayer";
import * as DataStore from "@api/DataStore";
import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { MessageStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

import { getContextMessage } from "../viewRaw/messageContext";

interface Position { id: string; time: number; updated: number; }
interface Preferences { volume: number; muted: boolean; speed: number; positions: Position[]; }

const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];
const MAX_BYTES = 10 * 1024 * 1024;

let close: (() => void) | undefined;
let shortcut: ((key: string) => boolean) | undefined;
let owner: string | undefined;

function canPlay({ filename, content_type = "", size, url }: Record<string, any>) {
    const parsed = URL.parse(url);
    return !content_type.startsWith("video/")
        && (content_type.startsWith("audio/") || /\.(?:mp3|wav|ogg|opus|flac|m4a|aac)$/i.test(filename))
        && size <= MAX_BYTES
        && parsed?.protocol === "https:" && /^(?:cdn\.discordapp\.com|media\.discordapp\.net)$/.test(parsed.hostname);
}

const playable = (message?: Record<string, any>): Record<string, any>[] => message?.attachments?.filter(canPlay) ?? [];
const label = ({ filename }: Record<string, any>) => filename.startsWith("SPOILER_") ? "Spoiler media" : filename;

function clock(seconds: number) {
    const n = Math.floor(seconds);
    return `${n >= 3600 ? `${Math.floor(n / 3600)}:` : ""}${Math.floor(n / 60) % 60}:${String(n % 60).padStart(2, "0")}`;
}

async function open(attachment: Record<string, any>) {
    const userId = UserStore.getCurrentUser()?.id;
    if (!userId) return;
    close?.();

    const key = `zot:MediaPlayerPlus:${userId}`;
    let prefs: Preferences = { volume: 1, muted: false, speed: 1, positions: [] };
    let status = "";
    try {
        prefs = await DataStore.get<Preferences>(key) ?? prefs;
    } catch {
        status = "Preferences could not be loaded.";
    }
    close?.();

    let { volume, muted, speed } = prefs;
    let time = 0;
    let duration = 0;
    let loop = false;
    let playing = false;
    let ready = false;
    let lastSave = 0;

    const player = createAudioPlayer(attachment.url, {
        persistent: true,
        volume: volume * 100,
        speed,
        onEnded() {
            playing = false;
            time = 0;
            persist();
            view.update({ body: body() });
        },
        onError() {
            playing = false;
            status = "This media format or URL could not be played. Try Discord's regular download option.";
            view.update({ body: body() });
        },
    });
    if (muted) player.mute();

    function persist() {
        if (!ready || UserStore.getCurrentUser()?.id !== userId) return;
        lastSave = Date.now();
        const current = { id: attachment.id, time, updated: lastSave };
        DataStore.update<Preferences>(key, old => ({ volume, muted, speed, positions: [current, ...(old?.positions ?? []).filter(p => p.id !== attachment.id)].slice(0, 100) })).catch(() => { });
    }

    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            { type: "text", text: `${clock(time)} / ${clock(duration)}`, size: 14 },
            { type: "slider", id: "player-seek", value: time, markers: [0, duration || 1], stickToMarkers: false, disabled: !duration, action: "seek" },
            {
                type: "row",
                gap: 8,
                wrap: true,
                children: [
                    { type: "button", id: "player-back", label: "−10s", variant: "secondary", action: "back" },
                    { type: "button", id: "player-play", label: "Play / pause", action: "play" },
                    { type: "button", id: "player-forward", label: "+10s", variant: "secondary", action: "forward" },
                    { type: "button", id: "player-loop", label: loop ? "Loop on" : "Loop off", variant: loop ? "primary" : "secondary", action: "loop" },
                    { type: "button", id: "player-restart", label: "Restart media", variant: "secondary", action: "restart" },
                ],
            },
            { type: "text", text: "Speed", size: 14 },
            { type: "select", id: "player-speed", value: String(speed), options: SPEEDS.map(n => ({ label: `${n}×`, value: String(n) })), action: "speed" },
            { type: "text", text: `Volume ${Math.round(volume * 100)}%`, size: 14 },
            { type: "slider", id: "player-volume", value: volume * 100, markers: [0, 100], stickToMarkers: false, action: "volume" },
            { type: "checkbox", label: "Mute", value: muted, action: "mute" },
            { type: "text", text: "Player remembers volume, speed and up to 100 positions on this account. No autoplay.", size: 12, color: "muted" },
            ...(status ? [{ type: "text" as const, text: status, size: 12, color: "danger" }] : []),
        ],
    });

    function seek(to: number) {
        if (!duration) return;
        time = Math.max(0, Math.min(to, duration));
        player.seek(time);
        persist();
    }

    const timer = setInterval(async () => {
        if (!playing || !ready) return;
        const now = await player.time?.catch(() => time);
        if (!playing || now === undefined) return;
        time = now;
        if (Date.now() - lastSave >= 5000) persist();
        view.update({ body: body() });
    }, 1000);

    function cleanup() {
        if (close !== shut) return;
        close = shortcut = undefined;
        clearInterval(timer);
        persist();
        player.delete();
    }

    function shut() {
        cleanup();
        view.close();
    }

    function act(action: string, value?: string) {
        if (action === "close") return shut();
        if (action === "play") {
            playing = !playing;
            if (!playing) player.pause();
            else if (loop) player.loop();
            else player.play();
            persist();
        } else if (action === "back") seek(time - 10);
        else if (action === "forward") seek(time + 10);
        else if (action === "left") seek(time - 5);
        else if (action === "right") seek(time + 5);
        else if (action === "seek") seek(Number(value));
        else if (action === "restart") seek(0);
        else {
            if (action === "loop") {
                loop = !loop;
                if (playing) loop ? player.loop() : player.play();
            } else if (action === "speed") player.speed = speed = Number(value);
            else if (action === "volume") {
                volume = Number(value) / 100;
                player.volume = volume * 100;
            } else if (action === "mute") {
                muted = !muted;
                muted ? player.mute() : player.unmute();
            }
            persist();
        }
        view.update({ body: body() });
    }

    const view = openModal({
        title: label(attachment),
        size: "md",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "secondary" }],
        onClose: cleanup,
        onAction: act,
    });
    owner = userId;
    shortcut = key => {
        if (key !== "space" && key !== "left" && key !== "right") return false;
        act(key === "space" ? "play" : key);
        return true;
    };
    close = shut;

    player.duration?.then(length => {
        if (close !== shut) return;
        duration = length;
        ready = true;
        const resume = prefs.positions.find(p => p.id === attachment.id)?.time ?? 0;
        if (resume > 0 && resume < length - 1) seek(resume);
        view.update({ body: body() });
    }, () => { });
}

definePlugin({
    name: "MediaPlayerPlus",
    description: "Play audio attachments with remembered position, volume, speed, looping and seeking.",
    authors: [DeadboltDevs.Zot],
    tags: ["Media", "Utility"],

    contextMenus: {
        message(children, { channelId, messageId }) {
            const files = playable(channelId && messageId ? MessageStore.getMessage(channelId, messageId) : undefined);
            if (files.length) children.push([{
                id: "db-media-player",
                label: "Open enhanced player",
                children: files.map(a => ({ id: `db-player-${a.id}`, label: label(a), onClick: () => open(a) })),
            }]);
        },
    },

    gateway: {
        READY({ user }: { user: { id: string; }; }) {
            if (user.id !== owner) close?.();
        },
    },

    gatewayBefore: {
        "equicord:keydown"({ key, textInputFocused, ctrl, alt, meta }: Equicord.KeyEvent) {
            if (!textInputFocused && !ctrl && !alt && !meta && shortcut?.(key)) return false;
        },
    },

    start() {
        addMessageAccessory("MediaPlayerPlus", ({ message }) => {
            const files = playable(message);
            return files.length ? {
                type: "row",
                gap: 8,
                wrap: true,
                children: files.map(a => ({ type: "button", id: `db-player-${a.id}`, label: `Enhanced player: ${label(a)}`, size: "small", variant: "secondary", action: `${message.channel_id}:${message.id}:${a.id}` })),
            } : null;
        }, undefined, async ({ action = "" }) => {
            const [channelId, messageId, id] = action.split(":");
            const attachment = playable(await getContextMessage({ channelId, messageId })).find(a => a.id === id);
            if (attachment) open(attachment);
        });
    },

    stop() {
        removeMessageAccessory("MediaPlayerPlus");
        close?.();
    },
});
