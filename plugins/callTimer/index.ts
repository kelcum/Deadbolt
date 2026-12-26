import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, PermissionStore, UserStore, VoiceStateStore } from "@api/Stores";
import { addUserAreaButton, updateUserAreaButton } from "@api/UserArea";
import { Devs, EquicordDevs, PermissionsBits } from "@utils/constants";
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
        hidden: true,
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
        hidden: true,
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

const buttonId = "call-timer";
let removeButton: (() => void) | undefined;
let tick: number | undefined;
let lastLabel = "";
const rendered = new Map<string, { start: number; text: string; }>();

function duration(start: number, seconds: boolean): string {
    const elapsed = Math.max(0, Math.floor((Date.now() - start) / 1000));
    const values = [Math.floor(elapsed / 86400), Math.floor(elapsed / 3600) % 24, Math.floor(elapsed / 60) % 60, elapsed % 60];
    const first = values[0] ? 0 : values[1] || !seconds ? 1 : 2;
    const human = settings.store.format === "human";
    return values.slice(first, seconds ? 4 : 3).map((value, i) =>
        String(value).padStart(2, "0") + (human ? "dhms"[first + i] : "")
    ).join(human ? " " : ":");
}

function observedSince(userId: string) {
    const state = VoiceStateStore.getVoiceStateForUser(userId);
    if (typeof state?.observed_since !== "number") return;
    if (userId !== UserStore.getCurrentUser()?.id) {
        const channel = ChannelStore.getChannel(state.channel_id);
        if (!channel || (channel.type !== 1 && channel.type !== 3 && !PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel))) return;
    }
    return state.observed_since as number;
}

function clearButton() {
    removeButton?.();
    removeButton = undefined;
    lastLabel = "";
}

let readySelf: string | undefined;
let session: { channel: string; start: number; exact: boolean } | null | undefined;

function connectedAt(value?: number) {
    if (!value || value < 0) return;
    const time = value < 1e12 ? value * 1000 : value;
    if (time <= Date.now()) return time;
}

function updateSession(channel?: string, connected?: number) {
    const time = connectedAt(connected);
    if (!channel) session = null;
    else if (time || session?.channel !== channel) session = { channel, start: time ?? Date.now(), exact: !!time };
    refreshSelf();
}

function refreshSelf() {
    const id = readySelf ?? UserStore.getCurrentUser()?.id;
    if (session === null) return clearButton();
    const state = !session && id ? VoiceStateStore.getVoiceStateForUser(id) : undefined;
    const connected = connectedAt(state?.connected_at);
    const start = session?.start ?? connected ?? state?.observed_since;
    if (!start) return clearButton();
    const label = (session?.exact || connected ? "" : "≥") + duration(start, true);
    if (label === lastLabel) return;
    lastLabel = label;
    const meta = { node: { type: "text" as const, text: label, size: 12 }, label, showLabel: true, tooltip: "In voice " + label };
    if (removeButton) updateUserAreaButton(buttonId, meta);
    else removeButton = addUserAreaButton(buttonId, meta);
}

function refreshTimers() {
    refreshSelf();
    for (const [id, previous] of rendered) {
        if (previous.text === duration(previous.start, settings.store.showSeconds)) continue;
        rendered.delete(id);
        refreshMemberListDecorators(id);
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
        refreshSelf();
        tick = setInterval(refreshTimers, 1000);
    },
    stop() {
        session = readySelf = undefined;
        clearInterval(tick);
        tick = undefined;
        clearButton();
        rendered.clear();
    },
    gateway: {
        READY({ user }) {
            readySelf = user?.id;
            session = undefined;
            rendered.clear();
            refreshSelf();
            refreshMemberListDecorators();
        },
        CALL_CREATE({ channel_id, voice_states }) {
            const self = readySelf ?? UserStore.getCurrentUser()?.id;
            const state = voice_states?.find((row: { user_id: string }) => row.user_id === self);
            if (state) updateSession(channel_id, state.connected_at);
        },
        CALL_DELETE({ channel_id }) {
            const self = readySelf ?? UserStore.getCurrentUser()?.id;
            const channel = session === undefined && self ? VoiceStateStore.getVoiceStateForUser(self)?.channel_id : session?.channel;
            if (channel === channel_id) updateSession();
        },
        VOICE_STATE_UPDATE({ user_id, channel_id, connected_at }) {
            if (user_id === (readySelf ?? UserStore.getCurrentUser()?.id)) {
                const state = VoiceStateStore.getVoiceStateForUser(user_id);
                updateSession(channel_id, connected_at ?? (state?.channel_id === channel_id ? state?.connected_at : undefined));
            }
            rendered.delete(user_id);
            refreshMemberListDecorators(user_id);
        },
    },
    renderMemberListDecorator({ user }) {
        if (!settings.store.allCallTimers || !user?.id) return null;
        if (!settings.store.trackSelf && user.id === UserStore.getCurrentUser()?.id) return null;
        const start = observedSince(user.id);
        if (!start) return null;
        const text = duration(start, settings.store.showSeconds);
        rendered.set(user.id, { start, text });
        const tooltip = "In voice for at least " + text;
        return settings.store.showWithoutHover ? { text, tooltip } : { icon: "icons/Clock.svg", tooltip };
    },
    renderProfileSection: {
        render({ userId }) {
            if (!settings.store.showInHoverCard) return null;
            const start = observedSince(userId);
            if (!start) return null;
            return { type: "text", text: "In voice for at least " + duration(start, settings.store.showSeconds), color: "muted" };
        },
    },
});
