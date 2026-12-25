import { sendGatewayPayload } from "@api/Gateway";
import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { addMessageDecoration } from "@api/MessageDecorations";
import { addProfileSection } from "@api/ProfileSections";
import { definePluginSettings, Settings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore, UserStore, VoiceStateStore } from "@api/Stores";
import { Devs, EquicordDevs, PermissionsBits } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const settings = definePluginSettings({
    showInUserProfileModal: {
        type: OptionType.BOOLEAN,
        description: "Show a user's Voice Channel indicator in their profile next to the name",
        default: true,
        restartNeeded: true,
    },
    showInMemberList: {
        type: OptionType.BOOLEAN,
        description: "Show a user's Voice Channel indicator in the member and DMs list",
        default: true,
        restartNeeded: true,
    },
    showInMessages: {
        type: OptionType.BOOLEAN,
        description: "Show a user's Voice Channel indicator in messages",
        default: true,
        restartNeeded: true,
    },
});

async function handleVoiceIndicatorClick(event: Equicord.UiClickEvent): Promise<void> {
    let userId = event.userId;
    let fallbackAuthorName: string | undefined;
    if (!userId && event.messageId) {
        const msg = await getContextMessage(event);
        userId = msg?.author?.id;
        fallbackAuthorName = msg?.author?.global_name || msg?.author?.username;
    }
    if (!userId) {
        showToast?.("UserVoiceShow: no user selected.", "warning");
        return;
    }
    const user = UserStore.getUser(userId);
    const displayName = user?.global_name || user?.username || fallbackAuthorName || userId;
    const vs = VoiceStateStore.getVoiceStateForUser(userId);
    if (!vs?.channel_id) {
        showToast?.(`${displayName} is not currently in a tracked voice channel.`, "info");
        return;
    }
    const channelId = String(vs.channel_id);
    const ch = ChannelStore.getChannel(channelId);
    const guild = vs.guild_id ? GuildStore.getGuild(String(vs.guild_id)) : undefined;
    const flags: string[] = [];
    if (vs.self_mute || vs.mute) flags.push("Muted");
    if (vs.self_deaf || vs.deaf) flags.push("Deafened");
    if (vs.self_stream) flags.push("Streaming");
    if (vs.self_video) flags.push("Camera On");
    const chName = ch?.name || channelId;
    const lines = [
        `Channel: ${chName}${guild?.name ? ` (${guild.name})` : ""}`,
        participants(channelId),
        ...(flags.length ? [`Status: ${flags.join(", ")}`] : []),
    ];
    confirmAction({
        title: `${displayName} - Voice Channel`,
        body: lines.join("\n"),
        confirmText: "Join Voice Channel",
        onConfirm() {
            if (ch && ch.type !== 1 && ch.type !== 3 && !PermissionStore.can(PermissionsBits.CONNECT, ch)) {
                showToast?.("You cannot join the user's Voice Channel", "critical");
                return;
            }
            const myId = UserStore.getCurrentUser()?.id;
            const myVs = myId ? VoiceStateStore.getVoiceStateForUser(myId) : undefined;
            sendGatewayPayload(4, {
                guild_id: vs.guild_id ?? null,
                channel_id: channelId,
                self_mute: Boolean(myVs?.self_mute),
                self_deaf: Boolean(myVs?.self_deaf),
            });
            showToast?.(`Joining ${chName}…`, "success");
        },
    });
}

function participants(channelId: string) {
    const occupants = VoiceStateStore.getVoiceStatesForChannel(channelId);
    const names = occupants.slice(0, 13).map(state => {
        const user = UserStore.getUser(state.user_id) ?? state.member?.user;
        return state.member?.nick || user?.global_name || user?.username || state.user_id;
    });
    const extra = occupants.length > 13 ? ` +${occupants.length - 13} more` : "";
    return `Participants (${occupants.length}): ${names.join(", ")}${extra}`;
}

const MAX_TRACKED_USERS = 200;
const channels = new Map<string, string>();

let running = false;
const userDisposers = new Map<string, (() => void)[]>();

function clearUserVoice(userId: string): void {
    const disposers = userDisposers.get(userId);
    if (!disposers) return;
    for (const dispose of disposers) dispose();
    userDisposers.delete(userId);
    channels.delete(userId);
}

function clearAllUserVoice(): void {
    for (const disposers of userDisposers.values()) {
        for (const dispose of disposers) dispose();
    }
    userDisposers.clear();
    channels.clear();
}

function syncUserVoice(userId: string, channelId: string | null | undefined, summary?: string): void {
    clearUserVoice(userId);
    if (!running || !userId || !channelId) return;
    if (!settings.store.showInMessages && !settings.store.showInUserProfileModal) return;

    while (userDisposers.size >= MAX_TRACKED_USERS) {
        const oldest = userDisposers.keys().next().value;
        if (!oldest) break;
        clearUserVoice(oldest);
    }

    const ch = ChannelStore.getChannel(channelId);
    if (ch && ch.type !== 1 && ch.type !== 3 && !PermissionStore.can(PermissionsBits.VIEW_CHANNEL, ch) && !Settings.plugins.ShowHiddenChannels?.enabled) return;
    const chName = ch?.name ? `#${ch.name}` : "a voice channel";
    const meta: Equicord.UiSlotMeta = {
        icon: "icons/VoiceNormal.svg",
        label: "Voice Channel",
        tooltip: `In voice: ${chName}\n${summary ?? participants(channelId)}`,
        iconOnly: true,
        userId,
        authorId: userId,
        onClick(event) {
            void handleVoiceIndicatorClick({ ...event, userId: event.userId || userId });
        },
    };

    const disposers: (() => void)[] = [];
    if (settings.store.showInMessages) {
        disposers.push(addMessageDecoration(`user-voice-show-msg-${userId}`, meta, userId));
    }
    if (settings.store.showInUserProfileModal) {
        disposers.push(
            addProfileSection(
                `user-voice-show-profile-${userId}`,
                {
                    ...meta,
                    label: `In Voice: ${chName}`,
                    iconOnly: false,
                },
                userId,
            ),
        );
    }
    if (disposers.length) {
        channels.set(userId, channelId);
        userDisposers.set(userId, disposers);
    }
}

function hydrateGuildVoiceStates(guild: Record<string, any> | undefined): void {
    if (!running || !guild || !Array.isArray(guild.voice_states)) return;
    for (const vs of guild.voice_states) {
        if (typeof vs?.user_id === "string" && typeof vs?.channel_id === "string" && vs.channel_id) {
            syncUserVoice(vs.user_id, vs.channel_id);
        }
    }
}

function hydrateAllVoiceStates(clearFirst = true): void {
    if (clearFirst) clearAllUserVoice();
    if (!running) return;
    const summaries = new Map<string, string>();
    for (const vs of VoiceStateStore.getVoiceStates()) {
        if (!vs.user_id || !vs.channel_id) continue;
        if (!summaries.has(vs.channel_id)) summaries.set(vs.channel_id, participants(vs.channel_id));
        syncUserVoice(vs.user_id, vs.channel_id, summaries.get(vs.channel_id));
    }
}

definePlugin({
    name: "UserVoiceShow",
    description: "Shows an indicator when a user is in a Voice Channel",
    tags: ["Voice", "Appearance", "Friends"],
    authors: [Devs.Nuckyz, Devs.LordElias, EquicordDevs.omaw],
    isVencord: true,
    settings,

    start() {
        running = true;
        hydrateAllVoiceStates();
    },

    stop() {
        running = false;
        clearAllUserVoice();
    },

    renderMemberListDecorator({ user }) {
        if (!settings.store.showInMemberList || !user) return null;
        const vs = VoiceStateStore.getVoiceStateForUser(user.id);
        const channel = vs?.channel_id ? ChannelStore.getChannel(vs.channel_id) : undefined;
        if (!vs || !channel) return null;
        if (channel.type !== 1 && channel.type !== 3 && !PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel) && !Settings.plugins.ShowHiddenChannels?.enabled) return null;
        return {
            icon: vs.deaf || vs.self_deaf ? "icons/HeadphonesSlash.svg" : vs.mute || vs.self_mute ? "icons/MicrophoneSlash.svg" : "icons/VoiceNormal.svg",
            tooltip: `In voice${channel.name ? `: #${channel.name}` : ""}\n${participants(channel.id)}`,
            onClick: () => void openChannel?.(channel.id, channel.guild_id),
        };
    },

    gateway: {
        READY() { hydrateAllVoiceStates(); },
        READY_SUPPLEMENTAL() { hydrateAllVoiceStates(false); },
        GUILD_CREATE(guild: Record<string, any>) {
            hydrateGuildVoiceStates(guild);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null }) {
            if (typeof vs?.user_id !== "string") return;
            const previous = channels.get(vs.user_id);
            syncUserVoice(vs.user_id, vs.channel_id);
            refreshMemberListDecorators(vs.user_id);
            if (previous === vs.channel_id) return;
            for (const id of [previous, vs.channel_id]) {
                if (!id) continue;
                const summary = participants(id);
                for (const [user, channel] of [...channels]) {
                    if (channel !== id || user === vs.user_id) continue;
                    syncUserVoice(user, id, summary);
                    refreshMemberListDecorators(user);
                }
            }
        },
    },
});
