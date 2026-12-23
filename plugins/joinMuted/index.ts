import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MediaEngineStore, UserStore, VoiceActions, VoiceStateStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    deafen: {
        type: OptionType.BOOLEAN,
        description: "Also deafen you when you join.",
        default: false,
    },
    onSwitch: {
        type: OptionType.BOOLEAN,
        description: "Also mute you when you move from one voice channel to another.",
        default: false,
    },
    calls: {
        type: OptionType.BOOLEAN,
        description: "Also mute you when you join a DM or group call.",
        default: true,
    },
});

let current: string | null = null;

function ownChannel() {
    const me = UserStore.getCurrentUser();
    return me ? VoiceStateStore.getVoiceStateForUser(String(me.id))?.channel_id ?? null : null;
}

function applyMute() {
    const { deafen } = settings.store;
    if (deafen && !MediaEngineStore.isSelfDeaf()) VoiceActions.toggleSelfDeaf();
    else if (!MediaEngineStore.isSelfMute()) VoiceActions.toggleSelfMute();
}

definePlugin({
    name: "JoinMuted",
    description: "Mutes your mic whenever you join a voice channel or call, so you choose when people can hear you.",
    authors: [DeadboltDevs.K3],
    settings,

    gatewaySend: {
        VOICE_STATE_UPDATE({ channel_id }: { channel_id: string | null; }) {
            const previous = current;
            current = channel_id;
            if (!channel_id || channel_id === previous) return;
            if (previous && !settings.store.onSwitch) return;
            if (!settings.store.calls && !ChannelStore.getChannel(channel_id)?.guild_id) return;
            setTimeout(applyMute, 0);
        },
    },

    start() {
        current = ownChannel();
    },
});
