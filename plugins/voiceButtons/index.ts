const { OptionType, definePlugin, definePluginSettings, ui, gateway, stores, messages, RestAPI, native } = equicord;

const settings = definePluginSettings({
    showChatButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the chat button", restartNeeded: true },
    showMuteButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the mute button", restartNeeded: true },
    showDeafenButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the deafen button", restartNeeded: true },
    muteSoundboard: { type: OptionType.BOOLEAN, default: true, description: "Toggles their soundboard upon clicking deafen button." },
    disableVideo: { type: OptionType.BOOLEAN, default: true, description: "Toggles their video upon clicking deafen button." },
    useServer: { type: OptionType.BOOLEAN, description: "Use server mute/deafen instead of local when you have permission.", default: false },
    serverSelf: { type: OptionType.BOOLEAN, description: "Deafen / Mute yourself on the server when using mute/deafen.", default: false },
    showButtonsSelf: {
        type: OptionType.SELECT,
        description: "Whether you want to display buttons for your own user. Same functionality as other button(s) except it'll open DMs panel and mute/deafen for yourself upon clicking button(s).",
        restartNeeded: true,
        options: [
            { label: "Display", value: "display", default: true },
            { label: "Hide", value: "hide" },
            { label: "Disable", value: "disable" },
        ],
    },
    whichNameToShow: {
        type: OptionType.SELECT,
        description: "Choose whether to show nickname or username in tooltip.",
        options: [
            { label: "Both", value: "both", default: true },
            { label: "Global Name", value: "global" },
            { label: "Username", value: "username" },
        ],
    },
    buttonPosition: {
        type: OptionType.SELECT,
        description: "Choose where to place voice buttons in the voice user row.",
        options: [
            { label: "Left", value: "left", default: true },
            { label: "Right", value: "right" },
        ],
        onChange(value) {
            if (removeSlot) ui.memberList.update("voice-buttons", { buttonPosition: value });
        },
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "VoiceButtons",
    description: "Quickly DM, mute, or deafen any user right from the voice-call panel.",
    tags: ["Servers", "Utility", "Voice"],
    authors: [
        { name: "nicola02nb", id: "257900031351193600" },
        { name: "omaw", id: "1155026301791514655" },
    ],
    settings,

    start() {
        const buttons: Equicord.UiNode[] = [];
        if (settings.store.showChatButton) {
            buttons.push({ type: "button", id: "chat", label: "Chat", tooltip: "Open DMs", icon: "icons/Chat.svg", variant: "secondary", size: "small", action: "chat" });
        }
        if (settings.store.showMuteButton) {
            buttons.push({ type: "button", id: "mute", label: "Mute", tooltip: "Mute / Unmute", icon: "icons/MicrophoneSlash.svg", variant: "secondary", size: "small", action: "mute" });
        }
        if (settings.store.showDeafenButton) {
            buttons.push({ type: "button", id: "deafen", label: "Deafen", tooltip: "Deafen / Undeafen", icon: "icons/HeadphonesSlash.svg", variant: "secondary", size: "small", action: "deafen" });
        }
        if (!buttons.length) return;
        removeSlot = ui.memberList.add("voice-buttons", {
            header: true,
            icon: "icons/Microphone.svg",
            label: "Voice Actions",
            tooltip: "Quickly DM, mute, or deafen voice participants",
            buttonPosition: settings.store.buttonPosition,
            node: { type: "row", gap: 4, wrap: true, children: buttons },
            async onClick(event) {
                const me = stores.me();
                const targetId = event.userId;
                if (!targetId) {
                    native.showToast?.("Select a voice participant first.", "info");
                    return;
                }
                const self = targetId === me?.id;
                if (self && settings.store.showButtonsSelf !== "display") return;
                const user = stores.user(targetId);
                const globalName = user?.global_name;
                const username = user?.username;
                const handle = username ? `@${username}` : targetId;
                const displayName = settings.store.whichNameToShow === "global"
                    ? globalName || handle
                    : settings.store.whichNameToShow === "both" && globalName
                        ? `${globalName} / ${handle}`
                        : handle;

                if (event.action === "chat") {
                    if (self) {
                        native.openExternal?.("https://discord.com/channels/@me");
                        return;
                    }
                    try {
                        const { body } = await RestAPI.post<{ id: string }>({
                            url: "/users/@me/channels",
                            body: { recipient_id: targetId },
                        });
                        if (body?.id) native.openExternal?.(`https://discord.com/channels/@me/${body.id}`);
                    } catch {
                        native.showToast?.(`Could not open a DM with ${displayName}.`, "danger");
                    }
                    return;
                }
                if (event.action !== "mute" && event.action !== "deafen") return;
                const state = stores.voiceState(targetId);
                if (!state?.channel_id) {
                    native.showToast?.(`${displayName} is not in a tracked voice channel.`, "info");
                    return;
                }

                const deafen = event.action === "deafen";
                const guildId = state.guild_id || stores.channel(state.channel_id)?.guild_id;
                const canUseServer = Boolean(guildId && settings.store.useServer && (!self || settings.store.serverSelf));
                if (self && !canUseServer) {
                    const nextDeaf = deafen
                        ? !state.self_deaf
                        : (state.self_mute ? false : Boolean(state.self_deaf));
                    const nextMute = deafen
                        ? nextDeaf
                        : !state.self_mute;
                    gateway.send(4, {
                        guild_id: state.guild_id ?? null,
                        channel_id: state.channel_id,
                        self_mute: nextMute,
                        self_deaf: nextDeaf,
                    });
                    return;
                }

                if (!canUseServer || !guildId) {
                    native.showToast?.("Local participant audio controls are available in Discord's voice menu.", "info");
                    return;
                }
                const next = !(deafen ? state.deaf : state.mute);
                const verb = deafen ? (next ? "Deafen" : "Undeafen") : (next ? "Mute" : "Unmute");
                ui.modals.confirm({
                    title: `Server ${verb}`,
                    body: displayName,
                    confirmText: verb,
                    onConfirm() {
                        void RestAPI.patch({
                            url: `/guilds/${guildId}/members/${targetId}`,
                            body: deafen ? { deaf: next } : { mute: next },
                        }).catch(() => native.showToast?.(`Could not update voice state for ${displayName}.`, "danger"));
                    },
                });
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    commands: [
        {
            name: "vcmute",
            description: "Toggle self-mute/deafen or server-mute/deafen a user in voice chat",
            usage: "/vcmute [self|deaf|userId] [userId]",
            execute(ctx) {
                const rawFirst = ctx.args[0] || "self";
                const firstLower = rawFirst.toLowerCase();
                const secondId = ctx.args[1]?.replace(/\D/g, "") || "";
                const target = firstLower === "self" || firstLower === "deaf"
                    ? firstLower
                    : (rawFirst.replace(/\D/g, "") || rawFirst);
                const me = stores.me();
                const myVs = me?.id ? stores.voiceState(me.id) : undefined;
                if (target === "deaf" && secondId) {
                    const targetVs = stores.voiceState(secondId);
                    const gid = targetVs?.guild_id || myVs?.guild_id || stores.channel(ctx.channelId)?.guild_id;
                    if (gid && settings.store.useServer) {
                        const nextDeaf = !Boolean(targetVs?.deaf);
                        void RestAPI.patch({ url: `/guilds/${gid}/members/${secondId}`, body: { deaf: nextDeaf } })
                            .then(() => native.showToast?.(`Server ${nextDeaf ? "deafened" : "undeafened"} ${secondId}.`, "success"))
                            .catch(() => native.showToast?.(`Could not update server deafen for ${secondId}.`, "danger"));
                    } else {
                        messages.sendBotMessage(ctx.channelId, "VoiceButtons: enable 'useServer' in a server channel to server-deafen another user.");
                    }
                    return { cancel: true };
                }
                if (target === "self" || target === "deaf") {
                    if (!myVs?.channel_id) {
                        messages.sendBotMessage(ctx.channelId, "VoiceButtons: you are not currently in a voice channel.");
                        return { cancel: true };
                    }
                    const nextDeaf = target === "deaf"
                        ? !myVs.self_deaf
                        : (myVs.self_mute ? false : Boolean(myVs.self_deaf));
                    const nextMute = target === "deaf" ? nextDeaf : !myVs.self_mute;
                    gateway.send(4, {
                        guild_id: myVs.guild_id ?? null,
                        channel_id: myVs.channel_id,
                        self_mute: nextMute,
                        self_deaf: nextDeaf,
                    });
                    return { cancel: true };
                }
                const targetVs = stores.voiceState(target);
                const gid = targetVs?.guild_id || myVs?.guild_id || stores.channel(ctx.channelId)?.guild_id;
                if (gid && settings.store.useServer) {
                    const nextMute = !Boolean(targetVs?.mute);
                    void RestAPI.patch({ url: `/guilds/${gid}/members/${target}`, body: { mute: nextMute } })
                        .then(() => native.showToast?.(`Server ${nextMute ? "muted" : "unmuted"} ${target}.`, "success"))
                        .catch(() => native.showToast?.(`Could not update server mute for ${target}.`, "danger"));
                } else {
                    messages.sendBotMessage(ctx.channelId, "VoiceButtons: enable 'useServer' in a server channel to server-mute another user.");
                }
                return { cancel: true };
            },
        },
    ],
});
