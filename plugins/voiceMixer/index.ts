import { UserStore, VoiceStateStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { setUserMute, setUserVolume } from "@utils/native";
import definePlugin from "@utils/types";
import { getVoiceSettings } from "@utils/voiceSettings";

const MARKERS = [0, 25, 50, 75, 100, 125, 150, 175, 200];

let modal: Equicord.CustomModalHandle | undefined;
let users: Record<string, { volume: number; muted: boolean; }> = {};
let ceiling = 100;
let status = "";

function participants(): string[] {
    const me = UserStore.getCurrentUser()?.id;
    const channelId = me ? VoiceStateStore.getVoiceStateForUser(String(me))?.channel_id : undefined;
    return channelId ? VoiceStateStore.getVoiceStatesForChannel(channelId).map(state => String(state.user_id)).filter(id => id !== String(me)) : [];
}

function participant(id: string): Equicord.UiNode {
    const user = UserStore.getUser(id);
    const known = users[id];
    return {
        type: "card",
        bordered: true,
        padding: 12,
        gap: 8,
        children: [
            {
                type: "row",
                gap: 12,
                align: "center",
                justify: "between",
                children: [
                    { type: "text", text: `${user?.global_name ?? user?.username ?? id}${known ? ` (${known.volume}%)` : ""}`, weight: 600, flexGrow: 1 },
                    { type: "button", id: `mute-${id}`, label: known?.muted ? "Unmute locally" : "Mute locally", size: "small", variant: "secondary", disabled: !known, action: `mute:${id}` },
                ],
            },
            { type: "slider", id: `volume-${id}`, value: known?.volume ?? 100, markers: MARKERS, stickToMarkers: false, disabled: !known, action: `volume:${id}` },
        ],
    };
}

function render(): Equicord.UiNode {
    const ids = participants();
    return {
        type: "stack",
        gap: 12,
        children: [
            { type: "text", text: "Manage local participant volumes in your current voice channel. No audio recording or microphone changes." },
            {
                type: "row",
                gap: 12,
                align: "center",
                justify: "between",
                children: [
                    { type: "text", text: `Volume cap ${ceiling}%`, flexGrow: 1 },
                    { type: "button", id: "apply-cap", label: "Apply cap now", size: "small", disabled: !ids.some(id => users[id]), action: "cap" },
                ],
            },
            { type: "slider", id: "cap", value: ceiling, markers: MARKERS, stickToMarkers: false, action: "ceiling" },
            { type: "text", text: "Volume cap changes gain settings. It is not a peak limiter or hearing protection.", size: 12, color: "muted" },
            { type: "scroll", maxHeight: 360, gap: 8, children: ids.map(participant) },
            { type: "text", text: status || (ids.length ? `${ids.length} other ${ids.length === 1 ? "participant" : "participants"}` : "Nobody else is in a voice channel with you."), size: 12, color: "muted" },
        ],
    };
}

function draw() {
    modal?.update({ body: render() });
}

async function refresh() {
    const ids = participants();
    const read = ids.length ? await getVoiceSettings(ids) : null;
    if (!modal) return;
    if (read?.users) users = read.users;
    status = ids.length && !read?.users ? "Could not read the volumes. Reopen the mixer to try again." : "";
    draw();
}

function changeVolume(id: string, value: number) {
    const known = users[id];
    const volume = Math.min(200, Math.max(0, Math.round(value)));
    if (!known || !Number.isFinite(volume) || !participants().includes(id)) return;
    if (setUserVolume?.(id, volume)) known.volume = volume;
    else status = "Could not change volume.";
}

function onAction(action: string, value?: string) {
    const [kind, id] = action.split(":");
    status = "";
    if (kind === "close") return void modal?.close();
    if (kind === "ceiling") ceiling = Math.min(200, Math.max(0, Math.round(Number(value) || 0)));
    if (kind === "cap") {
        for (const user of participants()) if (users[user]?.volume > ceiling) changeVolume(user, ceiling);
    }
    if (kind === "volume") changeVolume(id, Number(value));
    if (kind === "mute" && users[id] && participants().includes(id)) {
        if (setUserMute?.(id, !users[id].muted)) users[id].muted = !users[id].muted;
        else status = "Could not change local mute.";
    }
    draw();
}

function open() {
    modal?.close();
    users = {};
    status = "";
    modal = openModal({
        title: "Voice mixer",
        size: "md",
        body: render(),
        footer: [{ id: "close", label: "Close", variant: "secondary", action: "close" }],
        onAction,
        onClose() {
            modal = undefined;
        },
    });
    refresh();
}

definePlugin({
    name: "VoiceMixer",
    description: "Adjust individual local voice volumes and mute states from one panel, with a manual volume cap.",
    authors: [DeadboltDevs.Zot],
    tags: ["Voice", "Utility"],

    toolboxActions: { "Voice mixer": open },
    settingsAboutComponent: () => ({ type: "button", id: "open-voice-mixer", label: "Open voice mixer", action: "open" }),
    onAboutAction(action) {
        if (action === "open") open();
    },

    gateway: {
        VOICE_STATE_UPDATE() {
            if (modal) refresh();
        },
    },

    stop() {
        modal?.close();
    },
});
