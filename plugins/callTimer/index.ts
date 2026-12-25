import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { definePluginSettings } from "@api/Settings";
import { GuildStore, UserStore, VoiceStateStore } from "@api/Stores";
import { addUserAreaButton, removeUserAreaButton, updateUserAreaButton } from "@api/UserArea";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    format: {
        type: OptionType.SELECT,
        description: "Compact or human readable format:",
        options: [
            { label: "30:23:00:42", value: "stopwatch", default: true },
            { label: "30d 23h 00m 42s", value: "human" },
        ],
    },
    allCallTimers: {
        type: OptionType.BOOLEAN,
        description: "Add call timer to all users in a server voice channel",
        restartNeeded: true,
        default: false,
    },
    showWithoutHover: {
        type: OptionType.BOOLEAN,
        description: "Always show the timer without needing to hover",
        restartNeeded: true,
        default: false,
    },
    showRoleColor: {
        type: OptionType.BOOLEAN,
        description: "Show the user's role color (if this plugin in enabled)",
        restartNeeded: false,
        default: false,
    },
    trackSelf: {
        type: OptionType.BOOLEAN,
        description: "Also track yourself",
        restartNeeded: false,
        default: false,
    },
    showSeconds: {
        type: OptionType.BOOLEAN,
        description: "Show seconds in the timer",
        restartNeeded: false,
        default: false,
    },
    watchLargeGuilds: {
        type: OptionType.BOOLEAN,
        description: "Track users in large guilds. This may cause lag if you're in a lot of large guilds with active voice users. Tested with up to 2000 active voice users with no issues.",
        restartNeeded: true,
        default: false,
    },
    showInHoverCard: {
        type: OptionType.BOOLEAN,
        description: "Show how long a user has been connected when hovering over them in a voice channel",
        default: true,
        restartNeeded: true,
    },
});

interface VoiceState {
    user_id?: string;
    guild_id?: string;
    channel_id?: string | null;
    connected_at?: number;
    member?: { roles?: string[]; };
}

interface VoiceGuild {
    id?: string;
    guild_id?: string;
    large?: boolean;
    voice_states?: VoiceState[];
}

const calls = new Map<string, { channel: string; guild?: string; since: number; roles?: string[]; }>();
let self: string | undefined;
let ticking: number | undefined;
let displayed = "";
let lastRefresh = 0;

function duration(since: number, seconds: boolean) {
    const elapsed = Math.max(0, Math.floor((Date.now() - since) / 1000));
    const days = Math.floor(elapsed / 86400);
    const hours = Math.floor(elapsed / 3600) % 24;
    const minutes = Math.floor(elapsed / 60) % 60;
    const human = settings.store.format === "human";
    const parts: string[] = [];
    if (days) parts.push(human ? days + "d" : String(days));
    if (days || hours || !seconds) parts.push(human ? hours + "h" : String(hours).padStart(2, "0"));
    if (minutes || parts.length || !seconds || !human) parts.push(human ? minutes + "m" : String(minutes).padStart(2, "0"));
    if (seconds) parts.push(human ? elapsed % 60 + "s" : String(elapsed % 60).padStart(2, "0"));
    return parts.join(human ? " " : ":");
}

function refresh() {
    const own = self && calls.get(self);
    if (own) {
        const text = duration(own.since, true);
        if (text !== displayed) {
            const node: Equicord.UiNode = { type: "text", text, size: 12 };
            if (displayed) updateUserAreaButton("call-timer", { node });
            else addUserAreaButton("call-timer", { node });
            displayed = text;
        }
    } else if (displayed) {
        removeUserAreaButton("call-timer");
        displayed = "";
    }
    const showMembers = settings.store.allCallTimers && calls.size > 0;
    if (showMembers && Date.now() - lastRefresh >= (settings.store.showSeconds ? 1000 : 60000)) {
        lastRefresh = Date.now();
        refreshMemberListDecorators();
    }
    if (own || showMembers) {
        ticking ??= setInterval(refresh, 1000);
    } else if (ticking !== undefined) {
        clearInterval(ticking);
        ticking = undefined;
    }
}

function record(state: VoiceState, guild = state.guild_id) {
    const { user_id: id, channel_id: channel } = state;
    if (!id) return;
    const old = calls.get(id);
    if (!channel) {
        if (!guild || old?.guild === guild) calls.delete(id);
        return;
    }
    const timestamp = Number(state.connected_at);
    const connected = timestamp < 1e12 ? timestamp * 1000 : timestamp;
    const since = connected > 0 && connected <= Date.now() ? connected
        : old?.channel === channel ? old.since : Date.now();
    calls.set(id, { channel, guild, since, roles: state.member?.roles ?? (old?.guild === guild ? old?.roles : undefined) });
}

function snapshot(guild: VoiceGuild, replace = true) {
    if (!Array.isArray(guild.voice_states)) return;
    const guildId = guild.guild_id ?? guild.id;
    if (replace && guildId) {
        const present = new Set(guild.voice_states.map(v => v.user_id));
        for (const [id, call] of calls) {
            if (guildId === call.guild && !present.has(id)) calls.delete(id);
        }
    }
    for (const state of guild.voice_states) {
        if (!guild.large || settings.store.watchLargeGuilds || state.user_id === self) record(state, guildId);
    }
}

definePlugin({
    name: "CallTimer",
    description: "Add call timers for all users in voice channels and in the connection status.",
    authors: [Devs.Ven, EquicordDevs.MaxHerbold, Devs.D3SOX],
    isVencord: true,
    isModified: true,
    tags: ["Voice", "Utility"],
    settings,

    start() {
        self = UserStore.getCurrentUser()?.id;
        for (const state of VoiceStateStore.getVoiceStates()) {
            if (state.user_id === self || settings.store.allCallTimers || settings.store.showInHoverCard) record(state);
        }
        refresh();
    },

    stop() {
        calls.clear();
        self = undefined;
        lastRefresh = 0;
        refresh();
    },

    gateway: {
        READY({ user, guilds }: { user?: { id: string; }; guilds?: VoiceGuild[]; }) {
            calls.clear();
            self = user?.id;
            for (const guild of guilds ?? []) snapshot(guild, false);
            refresh();
        },
        READY_SUPPLEMENTAL({ guilds }: { guilds?: VoiceGuild[]; }) {
            for (const guild of guilds ?? []) snapshot(guild, false);
            refresh();
        },
        GUILD_CREATE(guild: VoiceGuild) {
            snapshot(guild);
            refresh();
        },
        CALL_CREATE({ channel_id, voice_states }: { channel_id: string; voice_states?: VoiceState[] }) {
            if (!channel_id || !Array.isArray(voice_states)) return;
            for (const state of voice_states) record({ ...state, channel_id });
            refresh();
        },
        CALL_DELETE({ channel_id }: { channel_id: string }) {
            for (const [id, call] of calls) {
                if (call.channel === channel_id) calls.delete(id);
            }
            refresh();
        },
        GUILD_DELETE({ id }: { id: string; }) {
            snapshot({ id, voice_states: [] });
            if (settings.store.allCallTimers) refreshMemberListDecorators();
            refresh();
        },
        PASSIVE_UPDATE_V1(guild: VoiceGuild) {
            if (!guild.voice_states) return;
            snapshot(guild);
            if (settings.store.allCallTimers) refreshMemberListDecorators();
            refresh();
        },
        VOICE_STATE_UPDATE(state: VoiceState) {
            self ??= UserStore.getCurrentUser()?.id;
            record(state);
            if (settings.store.allCallTimers && state.user_id) refreshMemberListDecorators(state.user_id);
            refresh();
        },
    },

    renderMemberListDecorator({ type, guildId, user }) {
        if (!settings.store.allCallTimers || type !== "guild" || !guildId || !user?.id) return;
        if (user.id === self && !settings.store.trackSelf) return;
        const call = calls.get(user.id);
        if (!call || guildId !== call.guild) return;
        const text = duration(call.since, settings.store.showSeconds);
        if (!settings.store.showWithoutHover) return { icon: "icons/Clock.svg", tooltip: text };
        let color: string | undefined;
        if (settings.store.showRoleColor && call.roles?.length) {
            let highest = -1;
            for (const role of GuildStore.getGuild(guildId)?.roles ?? []) {
                const value = role.colors?.primary_color || role.color;
                if (!value || role.position <= highest || !call.roles.includes(role.id)) continue;
                color = "#" + value.toString(16).padStart(6, "0");
                highest = role.position;
            }
        }
        return { text, color };
    },

    renderProfileSection: {
        render({ userId }) {
            if (!settings.store.showInHoverCard) return;
            const call = calls.get(userId);
            if (call) return { type: "text", text: "In voice for " + duration(call.since, true) };
        },
    },
});
