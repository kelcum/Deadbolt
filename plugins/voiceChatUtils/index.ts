const { OptionType, definePlugin, definePluginSettings, RestAPI, stores, ui, native } = equicord;

const settings = definePluginSettings({
    waitAfter: {
        type: OptionType.SLIDER,
        description: "Amount of API actions to perform before waiting (to avoid rate limits)",
        default: 5,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20],
    },
    waitSeconds: {
        type: OptionType.SLIDER,
        description: "Time to wait between each action (in seconds)",
        default: 2,
        markers: [1, 1.5, 2, 2.5, 3, 3.5, 4, 4.5, 5, 5.5, 6, 6.5, 7, 7.5, 8, 8.5, 9, 9.5, 10],
    },
});

let selfId: string | null = null;
let runGeneration = 0;
const activeTimers = new Set<number>();
const userVoice = new Map<string, { guildId: string; channelId: string }>();
const menuCleanups: (() => void)[] = [];

function sleepCancellable(ms: number): Promise<void> {
    return new Promise(resolve => {
        const id = setTimeout(() => {
            activeTimers.delete(id);
            resolve();
        }, ms);
        activeTimers.add(id);
    });
}

function listOtherVoiceChannels(guildId: string, currentChannelId: string): Array<{ id: string; name: string }> {
    return stores.channels(guildId)
        .filter(ch => (ch?.type === 2 || ch?.type === 13) && typeof ch?.id === "string" && ch.id !== currentChannelId)
        .map(ch => ({ id: String(ch.id), name: String(ch.name || ch.id) }));
}

function recordGuildVoiceStates(g: Record<string, any>): void {
    if (typeof g?.id !== "string" || !Array.isArray(g.voice_states)) return;
    for (const vs of g.voice_states) {
        if (typeof vs?.user_id === "string" && typeof vs?.channel_id === "string") {
            userVoice.set(vs.user_id, { guildId: g.id, channelId: vs.channel_id });
        }
    }
}

function getChannelVoiceContext(preferredChannelId?: string, preferredGuildId?: string): { guildId: string; channelId: string; userIds: string[] } | null {
    const meId = selfId ?? stores.me()?.id ?? null;
    const selfState = meId ? userVoice.get(meId) : undefined;
    const channelId = preferredChannelId || selfState?.channelId || (meId ? stores.voiceState(meId)?.channel_id : undefined);
    if (!channelId) return null;

    const ch = stores.channel(channelId);
    const guildId = preferredGuildId || ch?.guild_id || (selfState && selfState.channelId === channelId ? selfState.guildId : undefined);
    if (!guildId) return null;

    const ids = new Set<string>();
    for (const [uid, st] of userVoice) {
        if (st.guildId === guildId && st.channelId === channelId) ids.add(uid);
    }
    for (const st of stores.voiceChannelUsers(channelId)) {
        if (typeof st?.user_id === "string") ids.add(st.user_id);
    }
    return { guildId, channelId, userIds: Array.from(ids) };
}

async function runBulkPatch(
    guildId: string,
    userIds: string[],
    body: Record<string, Equicord.Json>,
    label: string,
    bypassSelf = false,
): Promise<void> {
    const meId = selfId ?? stores.me()?.id ?? null;
    const targets = bypassSelf ? userIds : userIds.filter(uid => uid !== meId);
    if (targets.length === 0) {
        native.showToast?.("VoiceChatUtilities: no other users in voice channel.", "info");
        return;
    }

    const batch = Math.max(1, Math.round(Number(settings.store.waitAfter) || 5));
    const waitMs = Math.max(0, (Number(settings.store.waitSeconds) || 2) * 1000);
    const gen = runGeneration;
    let count = 0;
    for (const uid of targets) {
        if (gen !== runGeneration) return;
        await RestAPI.patch({ url: `/guilds/${guildId}/members/${uid}`, body }).catch(() => {});
        count++;
        if (count % batch === 0 && count < targets.length && waitMs > 0) {
            await sleepCancellable(waitMs);
            if (gen !== runGeneration) return;
        }
    }
    if (gen === runGeneration) {
        native.showToast?.(`VoiceChatUtilities: ${label} ${count} user(s).`, "success");
    }
}

function mentionVoiceUsers(ctx: { userIds: string[] }): string | null {
    const meId = selfId ?? stores.me()?.id ?? null;
    const mentions = ctx.userIds
        .filter(uid => uid && uid !== meId)
        .map(uid => `<@${uid}>`);
    if (mentions.length === 0) {
        native.showToast?.("VoiceChatUtilities: no other users in voice channel.", "info");
        return null;
    }
    const text = `${mentions.join(" ")} `;
    native.copyToClipboard?.(text);
    native.showToast?.(`Copied ${mentions.length} voice mention(s) to clipboard.`, "success");
    return text;
}

definePlugin({
    name: "VoiceChatUtilities",
    description: "This plugin allows you to perform multiple actions on an entire channel (move, mute, disconnect, etc.) (originally by dutake)",
    authors: [
        { name: "D3SOX", id: "201052085641281538" },
        { name: "nickwoah", id: "644298972420374528" },
    ],
    tags: ["Chat", "Servers", "Voice"],
    settings,

    start() {
        const me = stores.me();
        if (typeof me?.id === "string") selfId = me.id;
        for (const g of stores.guilds()) recordGuildVoiceStates(g);

        const items: Array<{ id: string; label: string; icon: string; danger?: boolean; run: (ev: Equicord.UiClickEvent) => void }> = [
            {
                id: "voice-tools-mention-all",
                label: "Voice Tools: Mention all Users",
                icon: "icons/At.svg",
                run(ev) {
                    const ctx = getChannelVoiceContext(ev.channelId, ev.guildId);
                    if (!ctx) {
                        native.showToast?.("VoiceChatUtilities: select or join a server voice channel first.", "info");
                        return;
                    }
                    mentionVoiceUsers(ctx);
                },
            },
            {
                id: "voice-tools-disconnect-all",
                label: "Voice Tools: Disconnect all",
                icon: "icons/PhoneHangUp.svg",
                danger: true,
                run(ev) {
                    const ctx = getChannelVoiceContext(ev.channelId, ev.guildId);
                    if (!ctx) {
                        native.showToast?.("VoiceChatUtilities: select or join a server voice channel first.", "info");
                        return;
                    }
                    void runBulkPatch(ctx.guildId, ctx.userIds, { channel_id: null }, "disconnected", false);
                },
            },
            {
                id: "voice-tools-mute-all",
                label: "Voice Tools: Mute all",
                icon: "icons/MicrophoneSlash.svg",
                run(ev) {
                    const ctx = getChannelVoiceContext(ev.channelId, ev.guildId);
                    if (!ctx) {
                        native.showToast?.("VoiceChatUtilities: select or join a server voice channel first.", "info");
                        return;
                    }
                    void runBulkPatch(ctx.guildId, ctx.userIds, { mute: true }, "muted", false);
                },
            },
            {
                id: "voice-tools-unmute-all",
                label: "Voice Tools: Unmute all",
                icon: "icons/Microphone.svg",
                run(ev) {
                    const ctx = getChannelVoiceContext(ev.channelId, ev.guildId);
                    if (!ctx) {
                        native.showToast?.("VoiceChatUtilities: select or join a server voice channel first.", "info");
                        return;
                    }
                    void runBulkPatch(ctx.guildId, ctx.userIds, { mute: false }, "unmuted", false);
                },
            },
            {
                id: "voice-tools-deafen-all",
                label: "Voice Tools: Deafen all",
                icon: "icons/HeadphonesSlash.svg",
                run(ev) {
                    const ctx = getChannelVoiceContext(ev.channelId, ev.guildId);
                    if (!ctx) {
                        native.showToast?.("VoiceChatUtilities: select or join a server voice channel first.", "info");
                        return;
                    }
                    void runBulkPatch(ctx.guildId, ctx.userIds, { deaf: true }, "deafened", false);
                },
            },
            {
                id: "voice-tools-undeafen-all",
                label: "Voice Tools: Undeafen all",
                icon: "icons/Headphones.svg",
                run(ev) {
                    const ctx = getChannelVoiceContext(ev.channelId, ev.guildId);
                    if (!ctx) {
                        native.showToast?.("VoiceChatUtilities: select or join a server voice channel first.", "info");
                        return;
                    }
                    void runBulkPatch(ctx.guildId, ctx.userIds, { deaf: false }, "undeafened", false);
                },
            },
            {
                id: "voice-tools-move-all",
                label: "Voice Tools: Move all",
                icon: "icons/ArrowsLeftRight.svg",
                run(ev) {
                    const ctx = getChannelVoiceContext(ev.channelId, ev.guildId);
                    if (!ctx) {
                        native.showToast?.("VoiceChatUtilities: select or join a server voice channel first.", "info");
                        return;
                    }
                    const others = listOtherVoiceChannels(ctx.guildId, ctx.channelId);
                    if (others.length === 0) {
                        native.showToast?.("VoiceChatUtilities: no other voice channels in this server.", "info");
                        return;
                    }
                    if (others.length === 1) {
                        const dest = others[0];
                        ui.modals.confirm({
                            title: "Move all users",
                            body: `Move ${ctx.userIds.length} user(s) to #${dest.name}?`,
                            confirmText: "Move all",
                            onConfirm() {
                                void runBulkPatch(ctx.guildId, ctx.userIds, { channel_id: dest.id }, `moved to #${dest.name}`, true);
                            },
                        });
                        return;
                    }
                    const modal = ui.modals.open({
                        title: "Move all users",
                        size: "sm",
                        body: {
                            type: "scroll",
                            maxHeight: 320,
                            gap: 6,
                            children: others.map(c => ({
                                type: "button",
                                id: `move-${c.id}`,
                                label: c.name,
                                variant: "secondary",
                                action: c.id,
                            })),
                        },
                        onAction(action) {
                            const dest = others.find(c => c.id === action);
                            if (!dest) return;
                            modal.close();
                            void runBulkPatch(ctx.guildId, ctx.userIds, { channel_id: dest.id }, `moved to #${dest.name}`, true);
                        },
                    });
                },
            },
        ];

        for (const item of items) {
            menuCleanups.push(
                ui.contextMenus.add("channel-context", {
                    id: item.id,
                    label: item.label,
                    icon: item.icon,
                    danger: item.danger,
                    onClick: item.run,
                }),
            );
        }
    },

    stop() {
        runGeneration++;
        for (const id of activeTimers) clearTimeout(id);
        activeTimers.clear();
        while (menuCleanups.length) menuCleanups.pop()?.();
        selfId = null;
        userVoice.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string }; guilds?: Record<string, any>[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            userVoice.clear();
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuildVoiceStates(g);
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuildVoiceStates(g);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; guild_id?: string; channel_id?: string | null }) {
            if (typeof vs?.user_id !== "string") return;
            if (typeof vs.channel_id === "string" && typeof vs.guild_id === "string") {
                userVoice.set(vs.user_id, { guildId: vs.guild_id, channelId: vs.channel_id });
            } else {
                userVoice.delete(vs.user_id);
            }
        },
    },
});
