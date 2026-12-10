const { OptionType, definePlugin, definePluginSettings, storage, stores, native, gateway } = equicord;

const STORAGE_KEY = "lastVoiceSession";

interface SavedSession {
    guildId: string | null;
    channelId: string;
    isDm: boolean;
    savedAt: number;
    selfMute?: boolean;
    selfDeaf?: boolean;
}

let selfId: string | null = null;
const dmChannels = new Set<string>();
const channelOccupants = new Map<string, Set<string>>();
let rejoinTimer: number | null = null;

const settings = definePluginSettings({
    rejoinDelay: {
        type: OptionType.SLIDER,
        description: "Set Delay before rejoining voice channel.",
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 2,
    },
    rejoinTimeout: {
        type: OptionType.SLIDER,
        description: "Don't attempt to rejoin after this many seconds have passed since disconnecting.",
        markers: [5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100, 105, 110, 115, 120],
        default: 30,
    },
    preventReconnectIfCallEnded: {
        type: OptionType.SELECT,
        description: "Do not reconnect if the call has ended or the voice channel is empty or does not exist.",
        options: [
            { label: "None", value: "none", default: false },
            { label: "DMs only", value: "dms", default: false },
            { label: "Servers only", value: "servers", default: false },
            { label: "DMs and Servers", value: "both", default: true },
        ],
    },
    applyOnlyToDms: {
        type: OptionType.BOOLEAN,
        description: "Only apply to DMs.",
        default: false,
    },
});

function isDmChannel(channelId: string, guildId?: string | null): boolean {
    if (!guildId) return true;
    if (dmChannels.has(channelId)) return true;
    const ch = stores.channel(channelId);
    return ch?.type === 1 || ch?.type === 3;
}

function recordGuildVoiceStates(g: Record<string, any>): void {
    if (!Array.isArray(g?.voice_states)) return;
    for (const vs of g.voice_states) {
        if (typeof vs?.channel_id === "string" && typeof vs?.user_id === "string") {
            let s = channelOccupants.get(vs.channel_id);
            if (!s) {
                s = new Set();
                channelOccupants.set(vs.channel_id, s);
            }
            s.add(vs.user_id);
        }
    }
}

function isSelfCurrentlyInVoice(): boolean {
    const meId = selfId ?? stores.me()?.id ?? null;
    if (!meId) return false;
    for (const set of channelOccupants.values()) {
        if (set.has(meId)) return true;
    }
    return Boolean(stores.voiceState(meId)?.channel_id);
}

function shouldSkipEmpty(session: SavedSession): boolean {
    const mode = settings.store.preventReconnectIfCallEnded;
    if (mode === "none") return false;
    if (mode === "dms" && !session.isDm) return false;
    if (mode === "servers" && session.isDm) return false;

    const meId = selfId ?? stores.me()?.id ?? null;
    const others = new Set<string>();
    const occ = channelOccupants.get(session.channelId);
    if (occ) {
        for (const uid of occ) {
            if (uid !== meId) others.add(uid);
        }
    }
    for (const st of stores.voiceChannelUsers(session.channelId)) {
        if (typeof st?.user_id === "string" && st.user_id !== meId) {
            others.add(st.user_id);
        }
    }
    return others.size === 0;
}

definePlugin({
    name: "VoiceRejoin",
    description: "Rejoins DM/Server call automatically when restarting Discord.",
    authors: [
        { name: "omaw", id: "1155026301791514655" },
        { name: "Key", id: "1230319937155760131" },
    ],
    tags: ["Servers", "Utility", "Voice"],
    settings,

    start() {
        const me = stores.me();
        if (typeof me?.id === "string") selfId = me.id;
        for (const g of stores.guilds()) recordGuildVoiceStates(g);
        if (selfId) {
            const vs = stores.voiceState(selfId);
            if (typeof vs?.channel_id === "string") {
                const isDm = isDmChannel(vs.channel_id, vs.guild_id);
                if (!settings.store.applyOnlyToDms || isDm) {
                    const session: SavedSession = {
                        guildId: typeof vs.guild_id === "string" ? vs.guild_id : null,
                        channelId: vs.channel_id,
                        isDm,
                        savedAt: Date.now(),
                        selfMute: Boolean(vs.self_mute),
                        selfDeaf: Boolean(vs.self_deaf),
                    };
                    storage.set(STORAGE_KEY, session as unknown as Equicord.Json);
                }
            }
        }
    },

    stop() {
        if (rejoinTimer !== null) {
            clearTimeout(rejoinTimer);
            rejoinTimer = null;
        }
        selfId = null;
        dmChannels.clear();
        channelOccupants.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (rejoinTimer !== null) {
                clearTimeout(rejoinTimer);
                rejoinTimer = null;
            }
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            dmChannels.clear();
            channelOccupants.clear();
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (typeof ch?.id === "string") dmChannels.add(ch.id);
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuildVoiceStates(g);
            }

            const saved = storage.get<SavedSession | null>(STORAGE_KEY, null);
            if (!saved || typeof saved.channelId !== "string") return;
            const ageSec = (Date.now() - saved.savedAt) / 1000;
            if (ageSec > (Number(settings.store.rejoinTimeout) || 30)) {
                storage.delete(STORAGE_KEY);
                return;
            }
            if (settings.store.applyOnlyToDms && !saved.isDm) {
                storage.delete(STORAGE_KEY);
                return;
            }

            const rawDelay = Number(settings.store.rejoinDelay);
            const delayMs = Math.max(0, (Number.isFinite(rawDelay) ? rawDelay : 2) * 1000);
            rejoinTimer = setTimeout(() => {
                rejoinTimer = null;
                const latest = storage.get<SavedSession | null>(STORAGE_KEY, null) ?? saved;
                const latestAgeSec = (Date.now() - latest.savedAt) / 1000;
                if (latestAgeSec > (Number(settings.store.rejoinTimeout) || 30)) {
                    storage.delete(STORAGE_KEY);
                    return;
                }
                if (settings.store.applyOnlyToDms && !latest.isDm) {
                    storage.delete(STORAGE_KEY);
                    return;
                }
                if (isSelfCurrentlyInVoice() || shouldSkipEmpty(latest)) {
                    storage.delete(STORAGE_KEY);
                    return;
                }
                storage.delete(STORAGE_KEY);
                gateway.send(4, {
                    guild_id: latest.guildId,
                    channel_id: latest.channelId,
                    self_mute: Boolean(latest.selfMute),
                    self_deaf: Boolean(latest.selfDeaf),
                });
                const ch = stores.channel(latest.channelId);
                const chLabel = ch?.name ? `#${ch.name} (${latest.channelId})` : `#${latest.channelId}`;
                native.showToast?.(`VoiceRejoin: rejoining voice channel ${chLabel}`, "info");
            }, delayMs);
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuildVoiceStates(g);
        },
        CALL_CREATE(data: { channel_id?: string; voice_states?: Array<{ user_id?: string; channel_id?: string }> }) {
            if (typeof data?.channel_id === "string") {
                dmChannels.add(data.channel_id);
                if (Array.isArray(data.voice_states)) {
                    recordGuildVoiceStates({ voice_states: data.voice_states });
                }
            }
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null; guild_id?: string | null; self_mute?: boolean; self_deaf?: boolean }) {
            if (typeof vs?.user_id !== "string") return;
            for (const set of channelOccupants.values()) set.delete(vs.user_id);
            if (typeof vs.channel_id === "string") {
                let s = channelOccupants.get(vs.channel_id);
                if (!s) {
                    s = new Set();
                    channelOccupants.set(vs.channel_id, s);
                }
                s.add(vs.user_id);
            }
            const meId = selfId ?? stores.me()?.id ?? null;
            if (meId && vs.user_id === meId) {
                if (typeof vs.channel_id === "string") {
                    const isDm = isDmChannel(vs.channel_id, vs.guild_id);
                    if (!settings.store.applyOnlyToDms || isDm) {
                        const session: SavedSession = {
                            guildId: typeof vs.guild_id === "string" ? vs.guild_id : null,
                            channelId: vs.channel_id,
                            isDm,
                            savedAt: Date.now(),
                            selfMute: Boolean(vs.self_mute),
                            selfDeaf: Boolean(vs.self_deaf),
                        };
                        storage.set(STORAGE_KEY, session as unknown as Equicord.Json);
                    }
                } else {
                    storage.delete(STORAGE_KEY);
                }
            }
        },
    },
});
