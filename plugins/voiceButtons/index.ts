import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, PermissionStore, UserStore, VoiceActions, VoiceStateStore } from "@api/Stores";
import { EquicordDevs, PermissionsBits } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import { openChannel, openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showChatButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the chat button", restartNeeded: true },
    showMuteButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the mute button", restartNeeded: true },
    showDeafenButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the deafen button", restartNeeded: true },
    muteSoundboard: { hidden: true, type: OptionType.BOOLEAN, default: true, description: "Toggles their soundboard upon clicking deafen button." },
    disableVideo: { hidden: true, type: OptionType.BOOLEAN, default: true, description: "Toggles their video upon clicking deafen button." },
    useServer: { type: OptionType.BOOLEAN, description: "Use server mute/deafen instead of local when you have permission.", default: false, disabled() { return !this.store.showMuteButton && !this.store.showDeafenButton; } },
    serverSelf: { type: OptionType.BOOLEAN, description: "Deafen / Mute yourself on the server when using mute/deafen.", default: false, disabled() { return !this.store.useServer && !this.store.showMuteButton && !this.store.showDeafenButton; } },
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
        hidden: true,
    },
});

definePlugin({
    name: "VoiceButtons",
    description: "Adds chat, mute and deafen buttons to voice participants in member and DM lists.",
    tags: ["Servers", "Utility", "Voice"],
    authors: [EquicordDevs.nicola02nb, EquicordDevs.omaw],
    settings,

    renderMemberListDecorator({ user, guildId }) {
        const targetId = user?.id;
        if (!targetId) return null;
        const voice = VoiceStateStore.getVoiceStateForUser(targetId);
        if (!voice?.channel_id || (guildId && voice.guild_id !== guildId)) return null;
        const channelId = voice.channel_id;
        const self = targetId === UserStore.getCurrentUser()?.id;
        const options = settings.store;
        if (self && options.showButtonsSelf === "hide") return null;
        const disabled = self && options.showButtonsSelf === "disable";
        const handle = user.username ? "@" + user.username : targetId;
        const displayName = options.whichNameToShow === "global" ? user.global_name || handle
            : options.whichNameToShow === "both" && user.global_name ? user.global_name + " / " + handle : handle;

        async function run(action: "chat" | "mute" | "deafen") {
            const state = VoiceStateStore.getVoiceStateForUser(targetId);
            if (disabled || !state || state.channel_id !== channelId) return;
            if (action === "chat") {
                if (self) {
                    openExternal?.("https://discord.com/channels/@me");
                    return;
                }
                const dm = ChannelStore.getChannels().find(ch => ch.type === 1 && (
                    ch.recipient_ids?.includes(targetId) || ch.recipients?.some((r: any) => (r?.id ?? r) === targetId)
                ));
                if (dm) {
                    openChannel?.(dm.id);
                    return;
                }
                try {
                    const { body } = await RestAPI.post<{ id: string }>({
                        url: "/users/@me/channels",
                        body: { recipient_id: targetId },
                    });
                    if (body?.id) openChannel?.(body.id);
                } catch {
                    showToast?.(`Could not open a DM with ${displayName}.`, "danger");
                }
                return;
            }
            const deafen = action === "deafen";
            const channel = ChannelStore.getChannel(state.channel_id);
            const guildId = state.guild_id || channel?.guild_id;
            const canUseServer = Boolean(guildId && settings.store.useServer && PermissionStore.can(deafen ? PermissionsBits.DEAFEN_MEMBERS : PermissionsBits.MUTE_MEMBERS, channel) && (!self || settings.store.serverSelf));
            if (self && !canUseServer) {
                if (deafen) VoiceActions.toggleSelfDeaf();
                else VoiceActions.toggleSelfMute();
                return;
            }

            if (!canUseServer || !guildId) {
                showToast?.("Local participant audio controls are available in Discord's voice menu.", "info");
                return;
            }
            const next = !(deafen ? state.deaf : state.mute);
            const verb = deafen ? (next ? "Deafen" : "Undeafen") : (next ? "Mute" : "Unmute");
            confirmAction({
                title: `Server ${verb}`,
                body: displayName,
                confirmText: verb,
                onConfirm() {
                    void RestAPI.patch({
                        url: `/guilds/${guildId}/members/${targetId}`,
                        body: deafen ? { deaf: next } : { mute: next },
                    }).catch(() => showToast?.(`Could not update voice state for ${displayName}.`, "danger"));
                },
            });
        }

        const buttons: Equicord.MemberListDecoration[] = [];
        for (const [action, enabled, icon, label] of [
            ["chat", options.showChatButton, "Chat", "Message"],
            ["mute", options.showMuteButton, "MicrophoneSlash", "Mute / Unmute"],
            ["deafen", options.showDeafenButton, "HeadphonesSlash", "Deafen / Undeafen"],
        ] as const) {
            if (!enabled) continue;
            buttons.push({
                icon: "icons/" + icon + ".svg", size: 16, color: disabled ? "muted" : "default",
                tooltip: disabled ? undefined : label + " " + displayName,
                onClick: disabled ? undefined : () => void run(action),
            });
        }
        return buttons;
    },

    gateway: {
        VOICE_STATE_UPDATE({ user_id }: { user_id: string; }) {
            refreshMemberListDecorators(user_id);
        },
    },
});
