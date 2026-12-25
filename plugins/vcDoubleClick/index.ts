import { ChannelStore, UserStore, VoiceStateStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const DOUBLE_CLICK_WINDOW_MS = 500;
const pending = new Map<string, number>();

function reset() {
    for (const timer of pending.values()) clearTimeout(timer);
    pending.clear();
}

definePlugin({
    name: "VoiceChatDoubleClick",
    description: "Join voice chats via double click instead of single click",
    tags: ["Voice"],
    authors: [Devs.Ven, Devs.D3SOX, Devs.sadan],
    isVencord: true,

    stop: reset,
    gateway: { READY: reset },

    gatewayBefore: {
        "equicord:voice-join"({ channel_id }: { channel_id: string }) {
            const channel = ChannelStore.getChannel(channel_id);
            if (channel?.type !== 2 && channel?.type !== 13) return;

            const timer = pending.get(channel_id);
            if (timer !== undefined) {
                clearTimeout(timer);
                pending.delete(channel_id);
                return;
            }

            const me = UserStore.getCurrentUser();
            if (me?.id && VoiceStateStore.getVoiceStateForUser(me.id)?.channel_id === channel_id) return;
            pending.set(channel_id, setTimeout(() => pending.delete(channel_id), DOUBLE_CLICK_WINDOW_MS));
            showToast?.("Click again to join.", "info");
            return false;
        },
    },
});
