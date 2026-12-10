const { definePlugin, ui, stores, native } = equicord;

const mutedGuilds = new Set<string>();
const voiceParticipants = new Map<string, Map<string, { channelId: string; streaming: boolean }>>();
const stageGuilds = new Set<string>();
let removeSlot: (() => void) | null = null;
let running = false;

function applyGuildSetting(entry: any): void {
    const guildId = entry?.guild_id;
    if (typeof guildId !== "string" || !guildId) return;
    if (entry.muted) mutedGuilds.add(guildId);
    else mutedGuilds.delete(guildId);
}

function recordVoiceState(vs: any, fallbackGuildId?: string): void {
    const guildId = String(vs?.guild_id ?? fallbackGuildId ?? "");
    const userId = String(vs?.user_id ?? "");
    if (!guildId || !userId) return;

    let guildMap = voiceParticipants.get(guildId);
    if (!vs.channel_id) {
        guildMap?.delete(userId);
        if (guildMap && guildMap.size === 0) voiceParticipants.delete(guildId);
        return;
    }
    if (!guildMap) {
        guildMap = new Map();
        voiceParticipants.set(guildId, guildMap);
    }
    guildMap.set(userId, {
        channelId: String(vs.channel_id),
        streaming: Boolean(vs.self_stream),
    });
}

function getActiveMutedServers(): Array<{ guildId: string; name: string; voiceCount: number; streams: number; hasStage: boolean }> {
    const out: Array<{ guildId: string; name: string; voiceCount: number; streams: number; hasStage: boolean }> = [];
    for (const guildId of mutedGuilds) {
        const participants = voiceParticipants.get(guildId);
        const voiceCount = participants?.size ?? 0;
        let streams = 0;
        if (participants) {
            for (const p of participants.values()) if (p.streaming) streams++;
        }
        const hasStage = stageGuilds.has(guildId);
        if (voiceCount > 0 || hasStage) {
            const name = String(stores.guild(guildId)?.name || guildId);
            out.push({ guildId, name, voiceCount, streams, hasStage });
        }
    }
    return out.sort((a, b) => b.voiceCount - a.voiceCount || a.name.localeCompare(b.name));
}

function onBadgeClick(): void {
    const active = getActiveMutedServers();
    if (!active.length) {
        native.showToast?.("No muted servers currently have voice or stage activity.", "info");
        return;
    }
    const lines = active.map(g => {
        const parts: string[] = [];
        if (g.voiceCount > 0) parts.push(`${g.voiceCount} in VC`);
        if (g.streams > 0) parts.push(`${g.streams} streaming`);
        if (g.hasStage) parts.push("Stage live");
        return `• ${g.name}: ${parts.join(", ")}`;
    });
    ui.modals.alert(`Active Muted Servers (${active.length})`, lines.join("\n"));
}

function refreshBadge(): void {
    if (!running) return;
    const active = getActiveMutedServers();
    if (active.length === 0) {
        removeSlot?.();
        removeSlot = null;
        return;
    }
    const totalVoice = active.reduce((sum, g) => sum + g.voiceCount, 0);
    const hasStream = active.some(g => g.streams > 0);
    const meta: Equicord.UiSlotMeta = {
        label: `${active.length}`,
        tooltip: `Active muted servers (${active.length}): ${active.slice(0, 3).map(g => `${g.name} (${g.voiceCount})`).join(", ")}`,
        active: true,
        color: hasStream ? "brand" : "default",
        icon: "icons/VoiceNormal.svg",
        showLabel: true,
        totalVoice,
        onClick: onBadgeClick,
    };
    if (!removeSlot) {
        removeSlot = ui.serverList.add("muted-servers-activity-badge", meta);
    } else {
        ui.serverList.update("muted-servers-activity-badge", meta);
    }
}

definePlugin({
    name: "MutedServersActivityBadge",
    description: "Keeps the servers activity badge visible even when server is muted.",
    tags: ["Servers", "Appearance", "Activity", "Voice"],
    authors: [{ name: "NiNoX", id: "123435354958200833" }],

    start() {
        running = true;
        mutedGuilds.clear();
        voiceParticipants.clear();
        stageGuilds.clear();

        for (const g of stores.guilds()) {
            const gid = typeof g?.id === "string" ? g.id : "";
            if (!gid) continue;
            if (Array.isArray(g.voice_states)) {
                for (const vs of g.voice_states) recordVoiceState(vs, gid);
            }
            if (Array.isArray(g.stage_instances) && g.stage_instances.length > 0) {
                stageGuilds.add(gid);
            }
        }

        refreshBadge();
    },

    stop() {
        running = false;
        removeSlot?.();
        removeSlot = null;
        mutedGuilds.clear();
        voiceParticipants.clear();
        stageGuilds.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            mutedGuilds.clear();
            voiceParticipants.clear();
            stageGuilds.clear();
            const ugs = Array.isArray(data?.user_guild_settings)
                ? data.user_guild_settings
                : Array.isArray(data?.user_guild_settings?.entries)
                    ? data.user_guild_settings.entries
                    : [];
            for (const entry of ugs) applyGuildSetting(entry);
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    const gid = typeof g?.id === "string" ? g.id : "";
                    if (!gid) continue;
                    if (Array.isArray(g.voice_states)) {
                        for (const vs of g.voice_states) recordVoiceState(vs, gid);
                    }
                    if (Array.isArray(g.stage_instances) && g.stage_instances.length > 0) {
                        stageGuilds.add(gid);
                    }
                }
            }
            refreshBadge();
        },
        USER_GUILD_SETTINGS_UPDATE(data: Record<string, any>) {
            applyGuildSetting(data);
            refreshBadge();
        },
        GUILD_CREATE(data: Record<string, any>) {
            const gid = typeof data?.id === "string" ? data.id : "";
            if (!gid) return;
            if (Array.isArray(data.voice_states)) {
                voiceParticipants.delete(gid);
                for (const vs of data.voice_states) recordVoiceState(vs, gid);
            }
            if (Array.isArray(data.stage_instances) && data.stage_instances.length > 0) {
                stageGuilds.add(gid);
            }
            refreshBadge();
        },
        GUILD_DELETE(data: Record<string, any>) {
            const gid = typeof data?.id === "string" ? data.id : "";
            if (!gid) return;
            mutedGuilds.delete(gid);
            voiceParticipants.delete(gid);
            stageGuilds.delete(gid);
            refreshBadge();
        },
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            recordVoiceState(data);
            refreshBadge();
        },
        STAGE_INSTANCE_CREATE(data: Record<string, any>) {
            if (typeof data?.guild_id === "string") {
                stageGuilds.add(data.guild_id);
                refreshBadge();
            }
        },
        STAGE_INSTANCE_DELETE(data: Record<string, any>) {
            if (typeof data?.guild_id === "string") {
                stageGuilds.delete(data.guild_id);
                refreshBadge();
            }
        },
    },
});
