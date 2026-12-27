import { ChannelStore, UserStore, VoiceStateStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { setVoiceChatOpen } from "@utils/native";
import definePlugin from "@utils/types";

const VOICE = [2, 13];

let current: string | null = null;

definePlugin({
    name: "VoiceChatAutoOpen",
    description: "Opens the text chat of a voice channel as soon as you join it.",
    tags: ["Voice", "Chat"],
    authors: [DeadboltDevs.K3],

    gatewaySend: {
        VOICE_STATE_UPDATE({ channel_id }: { channel_id: string | null; }) {
            const previous = current;
            current = channel_id;
            if (channel_id && channel_id !== previous && VOICE.includes(ChannelStore.getChannel(channel_id)?.type)) setVoiceChatOpen?.(channel_id, true);
        },
    },

    gateway: {
        VOICE_STATE_UPDATE({ user_id, channel_id }: { user_id: string; channel_id: string | null; }) {
            if (!channel_id && user_id === UserStore.getCurrentUser()?.id) current = null;
        },
    },

    start() {
        const me = UserStore.getCurrentUser();
        current = me && VoiceStateStore.getVoiceStateForUser(me.id)?.channel_id || null;
    },
});
