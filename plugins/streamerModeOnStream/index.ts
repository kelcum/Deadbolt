const { definePlugin, native, notices, stores } = equicord;

let selfId: string | null = null;
let streaming = false;
let noticeId: string | null = null;

function getSelfId(): string | null {
    return selfId ?? stores.me()?.id ?? null;
}

function isOwnStream(streamKey: unknown): boolean {
    const me = getSelfId();
    if (typeof streamKey !== "string" || !me) return false;
    const parts = streamKey.split(":");
    return parts[parts.length - 1] === me;
}

function setStreaming(active: boolean): void {
    if (streaming === active) return;
    streaming = active;
    if (active) {
        if (noticeId) notices.dismiss(noticeId);
        noticeId = notices.show({
            color: "STREAMER_MODE",
            message: "Streamer Mode enabled while you are streaming.",
            buttonText: "Dismiss",
            callback() {
                if (noticeId) {
                    notices.dismiss(noticeId);
                    noticeId = null;
                }
            },
        });
        native.showToast?.("Streamer Mode enabled (streaming)", "info");
    } else {
        if (noticeId) {
            notices.dismiss(noticeId);
            noticeId = null;
        }
        native.showToast?.("Streamer Mode disabled", "info");
    }
}

definePlugin({
    name: "StreamerModeOn",
    description: "Automatically enables streamer mode when you start streaming in Discord",
    authors: [{ name: "icedmarina", id: "594406131670188042" }],
    tags: ["Privacy", "Utility"],

    start() {
        selfId = stores.me()?.id ?? null;
        if (selfId) {
            const vs = stores.voiceState(selfId);
            if (vs?.channel_id && vs?.self_stream) {
                setStreaming(true);
            }
        }
    },

    stop() {
        if (noticeId) {
            notices.dismiss(noticeId);
            noticeId = null;
        }
        selfId = null;
        streaming = false;
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
        STREAM_CREATE(data: { stream_key?: string; streamKey?: string }) {
            if (isOwnStream(data?.stream_key ?? data?.streamKey)) setStreaming(true);
        },
        STREAM_DELETE(data: { stream_key?: string; streamKey?: string }) {
            if (isOwnStream(data?.stream_key ?? data?.streamKey)) setStreaming(false);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; self_stream?: boolean; channel_id?: string | null }) {
            const me = getSelfId();
            if (!me || vs?.user_id !== me) return;
            if (!vs.channel_id) {
                setStreaming(false);
            } else if (typeof vs.self_stream === "boolean") {
                setStreaming(vs.self_stream);
            }
        },
    },
});
