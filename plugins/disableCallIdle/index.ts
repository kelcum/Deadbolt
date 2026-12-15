import { sendGatewayPayload } from "@api/Gateway";
import { PresenceStore, UserStore, VoiceStateStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

let trackedVoiceChannelId: string | null = null;
let keepAliveTimer: number | null = null;

function isInVoice(): boolean {
    const me = UserStore.getCurrentUser();
    if (me?.id && VoiceStateStore.getVoiceStateForUser(me.id)?.channel_id) return true;
    return trackedVoiceChannelId !== null;
}

function sendActivePresenceKeepAlive(): void {
    if (!isInVoice()) return;
    try {
        const st = PresenceStore.getStatus();
        const curStatus = st?.status === "idle" ? "online" : (st?.status || "online");
        sendGatewayPayload(3, {
            since: null,
            activities: Array.isArray(st?.activities) ? st.activities : [],
            status: curStatus,
            afk: false,
        });
    } catch {
        // Gateway not ready yet
    }
}

definePlugin({
    name: "DisableCallIdle",
    description: "Disables automatically getting kicked from a DM voice call after 3 minutes and being moved to an AFK voice channel.",
    tags: ["Voice", "Utility"],
    authors: [Devs.Nuckyz],
    isVencord: true,

    start() {
        const me = UserStore.getCurrentUser();
        trackedVoiceChannelId = me?.id ? (VoiceStateStore.getVoiceStateForUser(me.id)?.channel_id ?? null) : null;
        if (keepAliveTimer !== null) clearInterval(keepAliveTimer);
        keepAliveTimer = setInterval(sendActivePresenceKeepAlive, 180_000);
    },

    stop() {
        trackedVoiceChannelId = null;
        if (keepAliveTimer !== null) {
            clearInterval(keepAliveTimer);
            keepAliveTimer = null;
        }
    },

    gateway: {
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const me = UserStore.getCurrentUser();
            if (me?.id && data?.user_id === me.id) {
                trackedVoiceChannelId = typeof data.channel_id === "string" ? data.channel_id : null;
            }
        },
    },

    gatewaySend: {
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            if (data && typeof data === "object" && "channel_id" in data) {
                trackedVoiceChannelId = typeof data.channel_id === "string" ? data.channel_id : null;
            }
        },
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!d || typeof d !== "object") return;
            if (isInVoice() && (d.afk === true || d.status === "idle")) {
                d.afk = false;
                if (d.status === "idle") d.status = "online";
                d.since = null;
                return d;
            }
        },
    },
});
