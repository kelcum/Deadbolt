const { definePlugin, storage, stores, ui, messages, native } = equicord;

const STORAGE_KEY = "totals";
const SAVE_INTERVAL_MS = 30_000;

let selfId: string | null = null;
let trackedChannelId: string | null = null;
const channelOccupants = new Map<string, Set<string>>();
const userChannel = new Map<string, string>();
const sessionStarts = new Map<string, number>();
const totals = new Map<string, number>();
let saveTimer: number | null = null;
let unregProfileSection: (() => void) | null = null;
let unregUserContext: (() => void) | null = null;

function loadTotals(): void {
    totals.clear();
    const raw = storage.get<unknown>(STORAGE_KEY, {});
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return;
    for (const [uid, secs] of Object.entries(raw as Record<string, unknown>)) {
        if (typeof secs === "number" && Number.isFinite(secs)) totals.set(uid, secs);
    }
}

function persistTotals(): void {
    const out: Record<string, number> = {};
    for (const [uid, secs] of totals) out[uid] = secs;
    storage.set(STORAGE_KEY, out as unknown as Equicord.Json);
}

function flushActive(): void {
    const now = Date.now();
    for (const [uid, started] of sessionStarts) {
        const delta = Math.floor((now - started) / 1000);
        if (delta > 0) {
            totals.set(uid, (totals.get(uid) ?? 0) + delta);
            sessionStarts.set(uid, started + delta * 1000);
        }
    }
}

function getLiveSeconds(userId: string): number {
    const stored = totals.get(userId) ?? 0;
    const startedAt = sessionStarts.get(userId);
    return startedAt !== undefined ? stored + Math.floor((Date.now() - startedAt) / 1000) : stored;
}

function formatDuration(seconds: number): string {
    const h = Math.floor(seconds / 3600);
    const m = Math.floor((seconds % 3600) / 60);
    const s = seconds % 60;
    if (h > 0) return `${h}h ${m}m ${s}s`;
    if (m > 0) return `${m}m ${s}s`;
    return `${s}s`;
}

function resolveUserLabel(userId: string): string {
    const u = stores.user(userId);
    return String(u?.global_name || u?.globalName || u?.username || userId);
}

function showUserVoiceTimeModal(userId?: string): void {
    if (userId) {
        const secs = getLiveSeconds(userId);
        const name = resolveUserLabel(userId);
        const liveTag = sessionStarts.has(userId) ? " (in voice now)" : "";
        ui.modals.alert(
            `Voice Time — ${name}`,
            secs > 0 ? `${formatDuration(secs)}${liveTag}` : "No recorded voice time with this user yet.",
        );
        return;
    }

    const allIds = new Set<string>([...totals.keys(), ...sessionStarts.keys()]);
    const ranked = Array.from(allIds)
        .map(uid => ({ uid, secs: getLiveSeconds(uid) }))
        .filter(x => x.secs > 0)
        .sort((a, b) => b.secs - a.secs)
        .slice(0, 20);

    if (ranked.length === 0) {
        ui.modals.alert("Voice Time", "No recorded voice time with any users yet.");
        return;
    }
    const lines = ranked.map((x, i) => `${i + 1}. ${resolveUserLabel(x.uid)} — ${formatDuration(x.secs)}${sessionStarts.has(x.uid) ? " (live)" : ""}`);
    ui.modals.alert("Voice Time Leaderboard", lines.join("\n"));
}

function startTracking(channelId: string): void {
    trackedChannelId = channelId;
    const now = Date.now();
    const occupants = new Set<string>(channelOccupants.get(channelId) ?? []);
    for (const st of stores.voiceChannelUsers(channelId)) {
        if (typeof st?.user_id === "string") occupants.add(st.user_id);
    }
    for (const uid of occupants) {
        if (uid !== selfId) sessionStarts.set(uid, now);
    }
    if (saveTimer === null) {
        saveTimer = setInterval(() => {
            flushActive();
            persistTotals();
        }, SAVE_INTERVAL_MS);
    }
}

function stopTracking(): void {
    if (saveTimer !== null) {
        clearInterval(saveTimer);
        saveTimer = null;
    }
    if (!trackedChannelId) return;
    flushActive();
    sessionStarts.clear();
    trackedChannelId = null;
    persistTotals();
}

function updateOccupant(userId: string, newChannel: string | null): void {
    const prev = userChannel.get(userId);
    if (prev) {
        channelOccupants.get(prev)?.delete(userId);
    }
    if (newChannel) {
        userChannel.set(userId, newChannel);
        let set = channelOccupants.get(newChannel);
        if (!set) {
            set = new Set();
            channelOccupants.set(newChannel, set);
        }
        set.add(userId);
    } else {
        userChannel.delete(userId);
    }
}

definePlugin({
    name: "VoiceStats",
    description: "Shows how long you've spent in voice with each user in their profile",
    authors: [{ name: "Moowi", id: "246128594756173824" }],
    tags: ["Voice", "Friends"],

    start() {
        loadTotals();
        const me = stores.me();
        if (typeof me?.id === "string") selfId = me.id;
        for (const g of stores.guilds()) {
            if (Array.isArray(g?.voice_states)) {
                for (const vs of g.voice_states) {
                    if (typeof vs?.user_id === "string") {
                        updateOccupant(vs.user_id, typeof vs.channel_id === "string" ? vs.channel_id : null);
                    }
                }
            }
        }
        for (const ch of stores.channels()) {
            if (typeof ch?.id === "string" && (ch.type === 2 || ch.type === 13)) {
                for (const vs of stores.voiceChannelUsers(ch.id)) {
                    if (typeof vs?.user_id === "string") updateOccupant(vs.user_id, ch.id);
                }
            }
        }
        if (selfId) {
            const myCh = userChannel.get(selfId) ?? stores.voiceState(selfId)?.channel_id;
            if (typeof myCh === "string") startTracking(myCh);
        }

        unregProfileSection = ui.profileSections.add("voice-stats", {
            icon: "icons/Microphone.svg",
            label: "Voice Time",
            tooltip: "View total voice time spent with this user",
            color: "default",
            onClick(event) {
                showUserVoiceTimeModal(event.userId);
            },
        });

        unregUserContext = ui.contextMenus.add("user-context", {
            id: "vc-voice-stats",
            label: "View Voice Time",
            icon: "icons/Microphone.svg",
            onClick(event) {
                if (!event.userId) {
                    showUserVoiceTimeModal();
                    return;
                }
                const secs = getLiveSeconds(event.userId);
                const name = resolveUserLabel(event.userId);
                native.showToast?.(
                    secs > 0 ? `Voice time with ${name}: ${formatDuration(secs)}` : `No recorded voice time with ${name}.`,
                    "info",
                );
            },
        });
    },

    stop() {
        unregProfileSection?.();
        unregProfileSection = null;
        unregUserContext?.();
        unregUserContext = null;
        stopTracking();
        totals.clear();
        channelOccupants.clear();
        userChannel.clear();
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string }; guilds?: { voice_states?: { user_id?: string; channel_id?: string | null }[] }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.voice_states)) {
                        for (const vs of g.voice_states) {
                            if (typeof vs?.user_id === "string") {
                                updateOccupant(vs.user_id, typeof vs.channel_id === "string" ? vs.channel_id : null);
                            }
                        }
                    }
                }
            }
        },
        GUILD_CREATE(g: { voice_states?: { user_id?: string; channel_id?: string | null }[] }) {
            if (Array.isArray(g?.voice_states)) {
                for (const vs of g.voice_states) {
                    if (typeof vs?.user_id === "string") {
                        updateOccupant(vs.user_id, typeof vs.channel_id === "string" ? vs.channel_id : null);
                    }
                }
            }
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null }) {
            const uid = vs?.user_id;
            if (typeof uid !== "string") return;
            const oldCh = userChannel.get(uid) ?? null;
            const newCh = typeof vs.channel_id === "string" ? vs.channel_id : null;
            updateOccupant(uid, newCh);

            const meId = selfId ?? stores.me()?.id ?? null;
            if (meId && uid === meId) {
                selfId = meId;
                if (!oldCh && newCh) startTracking(newCh);
                else if (oldCh && !newCh) stopTracking();
                else if (newCh && newCh !== oldCh) {
                    stopTracking();
                    startTracking(newCh);
                }
                return;
            }

            if (trackedChannelId && newCh === trackedChannelId && oldCh !== trackedChannelId) {
                sessionStarts.set(uid, Date.now());
            } else if (trackedChannelId && oldCh === trackedChannelId && newCh !== trackedChannelId) {
                const started = sessionStarts.get(uid);
                if (started !== undefined) {
                    const accrued = Math.floor((Date.now() - started) / 1000);
                    sessionStarts.delete(uid);
                    if (accrued > 0) {
                        totals.set(uid, (totals.get(uid) ?? 0) + accrued);
                        persistTotals();
                    }
                }
            }
        },
    },

    commands: [
        {
            name: "voicestats",
            description: "Show recorded voice time with a user or top voice companions",
            usage: "/voicestats [userId]",
            execute(ctx) {
                const uid = ctx.args[0]?.replace(/^<@!?(\d+)>$/, "$1");
                if (uid) {
                    const secs = getLiveSeconds(uid);
                    const name = resolveUserLabel(uid);
                    messages.sendBotMessage(
                        ctx.channelId,
                        secs > 0 ? `Voice time with ${name}: ${formatDuration(secs)}` : `No recorded voice time with ${name}.`,
                    );
                    return { cancel: true };
                }
                const allIds = new Set<string>([...totals.keys(), ...sessionStarts.keys()]);
                const ranked = Array.from(allIds)
                    .map(id => ({ id, secs: getLiveSeconds(id) }))
                    .filter(x => x.secs > 0)
                    .sort((a, b) => b.secs - a.secs)
                    .slice(0, 10);
                if (ranked.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "VoiceStats: no recorded voice time yet.");
                    return { cancel: true };
                }
                const summary = ranked.map((x, i) => `${i + 1}. ${resolveUserLabel(x.id)}: ${formatDuration(x.secs)}`).join("\n");
                messages.sendBotMessage(ctx.channelId, `Top Voice Time:\n${summary}`);
                return { cancel: true };
            },
        },
    ],
});
