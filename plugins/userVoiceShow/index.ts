import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, gateway, native } = equicord;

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
        native.showToast?.("UserVoiceShow: no user selected.", "warning");
        return;
    }
    const user = stores.user(userId);
    const displayName = user?.global_name || user?.username || fallbackAuthorName || userId;
    const vs = stores.voiceState(userId);
    if (!vs?.channel_id) {
        native.showToast?.(`${displayName} is not currently in a tracked voice channel.`, "info");
        return;
    }
    const channelId = String(vs.channel_id);
    const ch = stores.channel(channelId);
    const guild = vs.guild_id ? stores.guild(String(vs.guild_id)) : undefined;
    const occupants = stores.voiceChannelUsers(channelId);
    const occupantNames = occupants
        .slice(0, 13)
        .map(o => {
            const uid = String(o?.user_id ?? o?.id ?? "");
            const u = uid ? stores.user(uid) : undefined;
            return u?.global_name || u?.username || uid;
        })
        .filter(Boolean);
    const overflow = occupants.length > 13 ? ` +${occupants.length - 13} more` : "";
    const flags: string[] = [];
    if (vs.self_mute || vs.mute) flags.push("Muted");
    if (vs.self_deaf || vs.deaf) flags.push("Deafened");
    if (vs.self_stream) flags.push("Streaming");
    if (vs.self_video) flags.push("Camera On");
    const chName = ch?.name || channelId;
    const lines = [
        `Channel: ${chName}${guild?.name ? ` (${guild.name})` : ""}`,
        `Participants (${occupants.length}): ${occupantNames.length ? `${occupantNames.join(", ")}${overflow}` : occupants.length}`,
        ...(flags.length ? [`Status: ${flags.join(", ")}`] : []),
    ];
    ui.modals.confirm({
        title: `${displayName} — Voice Channel`,
        body: lines.join("\n"),
        confirmText: "Join Voice Channel",
        onConfirm() {
            const myId = stores.me()?.id;
            const myVs = myId ? stores.voiceState(myId) : undefined;
            gateway.send(4, {
                guild_id: vs.guild_id ?? null,
                channel_id: channelId,
                self_mute: Boolean(myVs?.self_mute),
                self_deaf: Boolean(myVs?.self_deaf),
            });
            native.showToast?.(`Joining ${chName}…`, "success");
        },
    });
}

const MAX_TRACKED_USERS = 200;

let running = false;
const userDisposers = new Map<string, (() => void)[]>();

function clearUserVoice(userId: string): void {
    const disposers = userDisposers.get(userId);
    if (!disposers) return;
    for (const dispose of disposers) dispose();
    userDisposers.delete(userId);
}

function clearAllUserVoice(): void {
    for (const disposers of userDisposers.values()) {
        for (const dispose of disposers) dispose();
    }
    userDisposers.clear();
}

function syncUserVoice(userId: string, channelId: string | null | undefined): void {
    clearUserVoice(userId);
    if (!running || !userId || !channelId) return;
    if (!settings.store.showInMessages && !settings.store.showInUserProfileModal) return;

    while (userDisposers.size >= MAX_TRACKED_USERS) {
        const oldest = userDisposers.keys().next().value;
        if (!oldest) break;
        clearUserVoice(oldest);
    }

    const ch = stores.channel(channelId);
    const chName = ch?.name ? `#${ch.name}` : "a voice channel";
    const meta: Equicord.UiSlotMeta = {
        icon: "icons/VoiceNormal.svg",
        label: "Voice Channel",
        tooltip: `In voice: ${chName}`,
        iconOnly: true,
        userId,
        authorId: userId,
        onClick(event) {
            void handleVoiceIndicatorClick({ ...event, userId: event.userId || userId });
        },
    };

    const disposers: (() => void)[] = [];
    if (settings.store.showInMessages) {
        disposers.push(ui.messageDecorations.add(`user-voice-show-msg-${userId}`, meta, userId));
    }
    if (settings.store.showInUserProfileModal) {
        disposers.push(
            ui.profileSections.add(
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
    const allVoiceStates = (stores as { voiceStates?: () => Record<string, any>[] }).voiceStates?.();
    if (Array.isArray(allVoiceStates)) {
        for (const vs of allVoiceStates) {
            if (typeof vs?.user_id === "string" && typeof vs?.channel_id === "string" && vs.channel_id) {
                syncUserVoice(vs.user_id, vs.channel_id);
            }
        }
    }
    for (const g of stores.guilds()) {
        hydrateGuildVoiceStates(g);
    }
    for (const ch of stores.channels()) {
        if (typeof ch?.id !== "string") continue;
        const t = Number(ch.type);
        if (t !== 2 && t !== 13) continue;
        for (const vs of stores.voiceChannelUsers(ch.id)) {
            const uid = String(vs?.user_id ?? vs?.id ?? "");
            if (uid && !userDisposers.has(uid)) {
                syncUserVoice(uid, ch.id);
            }
        }
    }
}

definePlugin({
    name: "UserVoiceShow",
    description: "Shows an indicator when a user is in a Voice Channel",
    tags: ["Voice", "Appearance", "Friends"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "LordElias", id: "319460781567639554" },
        { name: "omaw", id: "1155026301791514655" },
    ],
    settings,

    start() {
        running = true;
        hydrateAllVoiceStates();
    },

    stop() {
        running = false;
        clearAllUserVoice();
    },

    gateway: {
        READY(data: { guilds?: Record<string, any>[] }) {
            clearAllUserVoice();
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) hydrateGuildVoiceStates(g);
            }
            hydrateAllVoiceStates(false);
        },
        READY_SUPPLEMENTAL(data: { guilds?: Record<string, any>[] }) {
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) hydrateGuildVoiceStates(g);
            }
            hydrateAllVoiceStates(false);
        },
        GUILD_CREATE(guild: Record<string, any>) {
            hydrateGuildVoiceStates(guild);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null }) {
            if (typeof vs?.user_id !== "string") return;
            syncUserVoice(vs.user_id, typeof vs.channel_id === "string" ? vs.channel_id : null);
        },
    },

    commands: [
        {
            name: "whereis",
            description: "Show which voice channel a user is currently connected to",
            usage: "/whereis <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /whereis <userId>");
                    return { cancel: true };
                }
                const vs = stores.voiceState(userId);
                if (!vs?.channel_id) {
                    messages.sendBotMessage(ctx.channelId, `User ${userId} is not in a tracked voice channel.`);
                    return { cancel: true };
                }
                const ch = stores.channel(String(vs.channel_id));
                const guild = vs.guild_id ? stores.guild(String(vs.guild_id)) : undefined;
                const chName = ch?.name || vs.channel_id;
                const gName = guild?.name ? ` in ${guild.name}` : "";
                messages.sendBotMessage(ctx.channelId, `User ${userId} is in <#${vs.channel_id}> (${chName})${gName}.`);
                return { cancel: true };
            },
        },
    ],
});
