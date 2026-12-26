import { playAudio } from "@api/AudioPlayer";
import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { sendGatewayPayload } from "@api/Gateway";
import { dismissNotice, showNotice } from "@api/Notices";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, PermissionStore, UserStore, VoiceStateStore } from "@api/Stores";
import { Devs, EquicordDevs, PermissionsBits } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const NOTIFICATION_AUDIO_URL = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/waitForSlot/notification.mp3";

let waitingChannelId: string | null = null;
let noticeChannelId: string | null = null;
let activeNoticeId: string | null = null;
let notifPlayer: Equicord.AudioPlayer | null = null;

function disposeNotifPlayer(): void {
    if (!notifPlayer) return;
    try { notifPlayer.stop(); } catch {}
    try { notifPlayer.delete(); } catch {}
    notifPlayer = null;
}

function joinVoice(channel: Record<string, any>) {
    const me = UserStore.getCurrentUser();
    const current = me?.id ? VoiceStateStore.getVoiceStateForUser(me.id) : undefined;
    sendGatewayPayload(4, {
        guild_id: channel.guild_id,
        channel_id: channel.id,
        self_mute: Boolean(current?.self_mute),
        self_deaf: Boolean(current?.self_deaf),
    });
}

function dismissPrompt() {
    if (activeNoticeId) dismissNotice(activeNoticeId);
    activeNoticeId = null;
    noticeChannelId = null;
}

function checkWaitingChannel(): void {
    if (!waitingChannelId) return;
    const me = UserStore.getCurrentUser();
    if (me?.id && VoiceStateStore.getVoiceStateForUser(me.id)?.channel_id === waitingChannelId) {
        waitingChannelId = null;
        return;
    }
    const ch = ChannelStore.getChannel(waitingChannelId);
    if (!ch?.user_limit) {
        waitingChannelId = null;
        return;
    }
    const limit = Number(ch.user_limit ?? 0);
    const occupants = VoiceStateStore.getVoiceStatesForChannel(waitingChannelId);
    if (limit > 0 && occupants.length >= limit) return;

    const targetId = waitingChannelId;
    waitingChannelId = null;
    if (settings.store.notificationSound) {
        disposeNotifPlayer();
        notifPlayer = playAudio(NOTIFICATION_AUDIO_URL);
    }
    if (settings.store.autoJoin) {
        joinVoice(ch);
    } else {
        dismissPrompt();
        noticeChannelId = targetId;
        const noticeId = showNotice({
            message: `Hey, someone just left #${ch.name || targetId} and there's a spot for you now!`,
            buttonText: "Join",
            callback() {
                if (activeNoticeId !== noticeId) return;
                dismissPrompt();
                const target = ChannelStore.getChannel(targetId);
                if (!target) return;
                if (promptIfFull(targetId)) return;
                joinVoice(target);
            },
        });
        activeNoticeId = noticeId;
    }
}

function promptIfFull(channelId: string): boolean {
    const ch = ChannelStore.getChannel(channelId);
    if (!ch || Number(ch.type) !== 2 || !ch.guild_id) return false;
    if (PermissionStore.can(PermissionsBits.MOVE_MEMBERS, ch)) return false;
    const limit = Number(ch.user_limit ?? 0);
    if (!limit) return false;
    const me = UserStore.getCurrentUser();
    const occupants = VoiceStateStore.getVoiceStatesForChannel(channelId);
    if (me?.id && occupants.some(o => o?.user_id === me.id)) return false;
    if (occupants.length < limit) return false;

    if (waitingChannelId === channelId) return true;
    dismissPrompt();
    noticeChannelId = channelId;
    const noticeId = showNotice({
        message: `Voice channel ${ch.name || channelId} is full. Wait for a slot?`,
        buttonText: "Wait",
        callback() {
            if (activeNoticeId !== noticeId) return;
            dismissPrompt();
            waitingChannelId = channelId;
            checkWaitingChannel();
        },
    });
    activeNoticeId = noticeId;
    return true;
}

const settings = definePluginSettings({
    autoJoin: {
        type: OptionType.BOOLEAN,
        description: "Join the channel immediately instead of showing a notice.",
        default: false,
    },
    notificationSound: {
        type: OptionType.BOOLEAN,
        description: "Play a sound when a slot becomes available.",
        default: true,
    },
});

const ChannelContext: NavContextMenuPatchCallback = (children, { channelId }) => {
    const ch = channelId ? ChannelStore.getChannel(channelId) : undefined;
    if (!channelId || !ch || Number(ch.type) !== 2 || !Number(ch.user_limit ?? 0)) return;
    if (PermissionStore.can(PermissionsBits.MOVE_MEMBERS, ch)) return;
    if (VoiceStateStore.getVoiceStatesForChannel(channelId).length < Number(ch.user_limit)) return;
    const isWaiting = waitingChannelId === channelId;
    children.splice(-1, 0, {
        id: "vc-wait-for-slot",
        label: isWaiting ? "Leave Queue" : "Join Queue",
        onClick() {
            dismissPrompt();
            waitingChannelId = isWaiting ? null : channelId;
            checkWaitingChannel();
        },
    });
};

definePlugin({
    name: "WaitForSlot",
    description: "Automatically join a full voice channel when a slot opens.",
    tags: ["Servers", "Utility", "Voice"],
    authors: [EquicordDevs.omaw, Devs.prism],
    settings,

    contextMenus: {
        "channel-context": ChannelContext,
    },

    stop() {
        disposeNotifPlayer();
        dismissPrompt();
        waitingChannelId = null;
    },

    gateway: {
        READY() {
            dismissPrompt();
            waitingChannelId = null;
        },
        CHANNEL_DELETE(ch: { id?: string }) {
            if (ch?.id === noticeChannelId) dismissPrompt();
            if (waitingChannelId && ch?.id === waitingChannelId) {
                waitingChannelId = null;
            }
        },
        CHANNEL_UPDATE(ch: { id?: string }) {
            if (waitingChannelId && ch?.id === waitingChannelId) {
                checkWaitingChannel();
            }
        },
        VOICE_STATE_UPDATE() {
            checkWaitingChannel();
        },
    },

    gatewaySendBefore: {
        VOICE_STATE_UPDATE(data: { channel_id?: string | null }) {
            if (typeof data?.channel_id === "string" && promptIfFull(data.channel_id)) return false;
        },
    },
});
