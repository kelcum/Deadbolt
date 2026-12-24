import { ChannelStore, UserStore, VoiceStateStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const DOUBLE_CLICK_WINDOW_MS = 500;
let pending: { channelId: string; time: number } | undefined;

definePlugin({
    name: "VoiceChatDoubleClick",
    description: "Join voice chats via double click instead of single click",
    tags: ["Voice"],
    authors: [Devs.Ven, Devs.D3SOX, Devs.sadan],
    isVencord: true,

    stop() {
        pending = undefined;
    },

    gatewayBefore: {
        "equicord:voice-join"({ channel_id }: { channel_id: string }) {
            const channel = ChannelStore.getChannel(channel_id);
            if (channel?.type !== 2 && channel?.type !== 13) return;

            const me = UserStore.getCurrentUser();
            if (me?.id && VoiceStateStore.getVoiceStateForUser(me.id)?.channel_id === channel_id) return;

            const now = Date.now();
            if (pending?.channelId === channel_id && now - pending.time <= DOUBLE_CLICK_WINDOW_MS) {
                pending = undefined;
                return;
            }

            pending = { channelId: channel_id, time: now };
            showToast?.("Click again to join.", "info");
            return false;
        },
    },
});
