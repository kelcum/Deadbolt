import { addServerListElement } from "@api/ServerList";
import { GuildStore, VoiceStateStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const muted = new Map<string, number>();
const speakers = new Map<string, string>();
const badges = new Map<string, () => void>();
let expiry: ReturnType<typeof setTimeout> | undefined;

function renderBadges() {
    clearTimeout(expiry);
    const now = Date.now();
    let next = Infinity;
    const active = new Set(speakers.values());
    for (const [id, until] of muted) {
        if (until <= now) muted.delete(id);
        else next = Math.min(next, until);
    }
    for (const [id, remove] of badges) {
        if (active.has(id) && muted.has(id)) continue;
        remove();
        badges.delete(id);
    }
    for (const id of active) {
        if (!muted.has(id) || badges.has(id)) continue;
        badges.set(id, addServerListElement("muted-voice-" + id, {
            position: "guild",
            icon: "icons/VoiceNormal.svg",
            badgeColor: "#248046",
        }, id));
    }
    if (Number.isFinite(next)) expiry = setTimeout(renderBadges, Math.min(next - now, 2147483647));
}

function recordMute(entry: Record<string, any>) {
    if (!entry.guild_id || typeof entry.muted !== "boolean") return;
    if (!entry.muted) muted.delete(entry.guild_id);
    else {
        const end = entry.mute_config?.end_time;
        muted.set(entry.guild_id, end ? Date.parse(end) || 0 : Infinity);
    }
}

function recordVoice(state: Record<string, any>) {
    if (!state.user_id) return;
    if (state.guild_id && state.channel_id) speakers.set(state.user_id, state.guild_id);
    else speakers.delete(state.user_id);
}

function refresh() {
    muted.clear();
    speakers.clear();
    GuildStore.getGuildSettings().forEach(recordMute);
    VoiceStateStore.getVoiceStates().forEach(recordVoice);
    renderBadges();
}

definePlugin({
    name: "MutedServersActivityBadge",
    description: "Keeps the servers activity badge visible even when server is muted.",
    tags: ["Servers", "Appearance", "Activity", "Voice"],
    authors: [Devs.NiNoX],
    isVencord: true,
    start: refresh,
    stop() {
        clearTimeout(expiry);
        for (const remove of badges.values()) remove();
        badges.clear();
        speakers.clear();
        muted.clear();
    },
    gateway: {
        READY: refresh,
        READY_SUPPLEMENTAL: refresh,
        GUILD_CREATE: refresh,
        GUILD_DELETE: refresh,
        USER_GUILD_SETTINGS_UPDATE(data: Record<string, any>) {
            recordMute(data);
            renderBadges();
        },
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            recordVoice(data);
            renderBadges();
        },
    },
});
