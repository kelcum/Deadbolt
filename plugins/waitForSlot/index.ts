const { OptionType, definePlugin, definePluginSettings, gateway, stores, ui, notices, native, audio, RestAPI, messages } = equicord;

const NOTIFICATION_AUDIO_URL = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/waitForSlot/notification.mp3";

let waitingChannelId: string | null = null;
let waitingChannelMeta: Record<string, any> | null = null;
let activeNoticeId: string | null = null;
let removeMenu: (() => void) | null = null;
let notifPlayer: ReturnType<typeof audio.createPlayer> | null = null;
let running = false;

function disposeNotifPlayer(): void {
    if (!notifPlayer) return;
    try { notifPlayer.stop(); } catch {}
    try { notifPlayer.delete(); } catch {}
    notifPlayer = null;
}

function isGuildVoiceChannel(ch: Record<string, any> | null | undefined): boolean {
    if (!ch || !ch.guild_id) return false;
    const t = Number(ch.type);
    return t === 2 || t === 13;
}

async function resolveChannel(channelId: string): Promise<Record<string, any> | undefined> {
    const cached = stores.channel(channelId);
    if (cached) return cached;
    try {
        const res = await RestAPI.get<Record<string, any>>({ url: `/channels/${channelId}` });
        if (res.ok && res.body?.id) return res.body;
    } catch {
        // ignore
    }
    return undefined;
}

function joinVoice(channel: Record<string, any>) {
    const me = stores.me();
    const current = me?.id ? stores.voiceState(me.id) : undefined;
    gateway.send(4, {
        guild_id: channel.guild_id,
        channel_id: channel.id,
        self_mute: Boolean(current?.self_mute),
        self_deaf: Boolean(current?.self_deaf),
    });
}

function setWaitingChannel(channelId: string | null, meta?: Record<string, any> | null) {
    waitingChannelId = channelId;
    waitingChannelMeta = channelId ? (meta ?? stores.channel(channelId) ?? waitingChannelMeta) : null;
    ui.contextMenus.update("channel-context", "vc-wait-for-slot", {
        label: channelId ? "Leave Queue" : "Join Queue",
        icon: "icons/Hourglass.svg",
    });
}

function checkWaitingChannel(): void {
    if (!waitingChannelId) return;
    const me = stores.me();
    if (me?.id && stores.voiceState(me.id)?.channel_id === waitingChannelId) {
        setWaitingChannel(null);
        return;
    }
    const ch = stores.channel(waitingChannelId) ?? waitingChannelMeta;
    if (!ch) {
        setWaitingChannel(null);
        return;
    }
    const limit = Number(ch.user_limit ?? 0);
    const occupants = stores.voiceChannelUsers(waitingChannelId);
    if (limit > 0 && occupants.length >= limit) return;

    const targetId = waitingChannelId;
    setWaitingChannel(null);
    if (settings.store.notificationSound) {
        disposeNotifPlayer();
        try {
            notifPlayer = audio.createPlayer(NOTIFICATION_AUDIO_URL, { volume: 1.0 });
            notifPlayer.play();
        } catch {
            disposeNotifPlayer();
            native.playAudio?.(NOTIFICATION_AUDIO_URL);
        }
    }
    if (settings.store.autoJoin) {
        joinVoice(ch);
        native.showToast?.(`WaitForSlot: slot opened in #${ch.name || targetId}, joining!`, "success");
    } else {
        if (activeNoticeId) {
            notices.dismiss(activeNoticeId);
            activeNoticeId = null;
        }
        const noticeId = notices.show({
            type: "INFO",
            message: `Hey, someone just left #${ch.name || targetId} and there's a spot for you now!`,
            buttonText: "Join",
            onOkClick() {
                notices.dismiss(noticeId);
                if (activeNoticeId === noticeId) activeNoticeId = null;
                joinVoice(ch);
                native.showToast?.(`WaitForSlot: joining #${ch.name || targetId}!`, "success");
            },
        });
        activeNoticeId = noticeId;
        native.showToast?.(`WaitForSlot: a slot opened in #${ch.name || targetId}!`, "info");
    }
}

function promptIfFull(channelId: string): void {
    if (!channelId || waitingChannelId === channelId) return;
    const ch = stores.channel(channelId);
    if (!ch || Number(ch.type) !== 2 || !ch.guild_id) return;
    const limit = Number(ch.user_limit ?? 0);
    if (!limit) return;
    const me = stores.me();
    const occupants = stores.voiceChannelUsers(channelId);
    if (me?.id && occupants.some(o => o?.user_id === me.id)) return;
    if (occupants.length < limit) return;

    if (activeNoticeId) {
        notices.dismiss(activeNoticeId);
        activeNoticeId = null;
    }
    const noticeId = notices.show({
        type: "INFO",
        message: `Voice channel ${ch.name || channelId} is full. Wait for a slot?`,
        buttonText: "Wait",
        onOkClick() {
            notices.dismiss(noticeId);
            if (activeNoticeId === noticeId) activeNoticeId = null;
            setWaitingChannel(channelId);
            native.showToast?.(`WaitForSlot: queued for #${ch.name || channelId}.`, "success");
        },
    });
    activeNoticeId = noticeId;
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

definePlugin({
    name: "WaitForSlot",
    description: "Automatically join a full voice channel when a slot opens.",
    tags: ["Servers", "Utility", "Voice"],
    authors: [
        { name: "omaw", id: "1155026301791514655" },
        { name: "prism", id: "390884143749136386" },
    ],
    settings,

    start() {
        running = true;
        removeMenu = ui.contextMenus.add("channel-context", {
            icon: "icons/Hourglass.svg",
            id: "vc-wait-for-slot",
            label: "Join Queue",
            onClick(event) {
                const channelId = event.channelId;
                if (!channelId) {
                    native.showToast?.("Right-click a server voice channel to join its queue.", "warning");
                    return;
                }
                const handleChannel = (ch: Record<string, any> | undefined) => {
                    if (!running) return;
                    if (!isGuildVoiceChannel(ch) || !ch) {
                        native.showToast?.("Right-click a server voice channel to join its queue.", "warning");
                        return;
                    }
                    const chName = ch.name || channelId;
                    if (waitingChannelId === channelId) {
                        setWaitingChannel(null);
                        native.showToast?.(`WaitForSlot: left queue for #${chName}.`, "info");
                        return;
                    }
                    const limit = Number(ch.user_limit ?? 0);
                    const occupants = stores.voiceChannelUsers(channelId);
                    if (!limit || occupants.length < limit) {
                        native.showToast?.(`There is already room in #${chName}.`, "info");
                        return;
                    }
                    setWaitingChannel(channelId, ch);
                    native.showToast?.(
                        `WaitForSlot: queued for #${chName} (${occupants.length}/${limit} users). Click again to cancel.`,
                        "success",
                    );
                };
                const cached = stores.channel(channelId);
                if (cached) {
                    handleChannel(cached);
                } else {
                    void resolveChannel(channelId).then(handleChannel);
                }
            },
        });
    },

    stop() {
        running = false;
        disposeNotifPlayer();
        if (activeNoticeId) {
            notices.dismiss(activeNoticeId);
            activeNoticeId = null;
        }
        removeMenu?.();
        removeMenu = null;
        waitingChannelId = null;
        waitingChannelMeta = null;
    },

    gateway: {
        CHANNEL_DELETE(ch: { id?: string }) {
            if (waitingChannelId && ch?.id === waitingChannelId) {
                setWaitingChannel(null);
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

    gatewaySend: {
        VOICE_STATE_UPDATE(data: { channel_id?: string | null }) {
            if (typeof data?.channel_id === "string") {
                promptIfFull(data.channel_id);
            }
        },
    },

    commands: [
        {
            name: "waitforslot",
            description: "Wait for a free slot in a full voice channel (usage: /waitforslot <channelId|cancel>)",
            usage: "/waitforslot <channelId|cancel>",
            execute(ctx) {
                const arg = (ctx.args[0] ?? "").replace(/[<#>]/g, "").trim();
                if (!arg || arg.toLowerCase() === "cancel" || arg.toLowerCase() === "stop") {
                    setWaitingChannel(null);
                    return { reply: "WaitForSlot: left voice queue." };
                }
                if (!/^\d{17,20}$/.test(arg)) return { reply: "Usage: /waitforslot <channelId|cancel>" };
                const cached = stores.channel(arg);
                if (cached) {
                    if (!isGuildVoiceChannel(cached)) return { reply: "Select a server voice channel." };
                    const limit = Number(cached.user_limit);
                    if (!limit || stores.voiceChannelUsers(arg).length < limit) return { reply: "That voice channel already has space." };
                    setWaitingChannel(arg, cached);
                    return { reply: `WaitForSlot: waiting for an open slot in voice channel ${arg}.` };
                }
                void resolveChannel(arg).then(channel => {
                    if (!running) return;
                    if (!isGuildVoiceChannel(channel) || !channel) {
                        messages.sendBotMessage(ctx.channelId, "Select a server voice channel.");
                        return;
                    }
                    const limit = Number(channel.user_limit);
                    if (!limit || stores.voiceChannelUsers(arg).length < limit) {
                        messages.sendBotMessage(ctx.channelId, "That voice channel already has space.");
                        return;
                    }
                    setWaitingChannel(arg, channel);
                    messages.sendBotMessage(ctx.channelId, `WaitForSlot: waiting for an open slot in voice channel ${arg}.`);
                });
                return { cancel: true };
            },
        },
    ],
});
