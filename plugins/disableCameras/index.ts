import { UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

let selfId: string | null = null;

function disableVideoInState(state: any) {
    if (state?.self_video !== true || !state.user_id) return;
    const me = selfId ?? UserStore.getCurrentUser()?.id;
    if (state.user_id === me) return;
    state.self_video = false;
    return state;
}

function disableVideos(data: any) {
    if (!Array.isArray(data?.voice_states)) return;
    let changed = false;
    for (const state of data.voice_states) {
        if (disableVideoInState(state)) changed = true;
    }
    if (changed) return data;
}

function disableSnapshotVideos(data: any) {
    let changed = false;
    for (const group of [data?.guilds, data?.calls]) {
        if (!Array.isArray(group)) continue;
        for (const entry of group) {
            if (disableVideos(entry)) changed = true;
        }
    }
    if (changed) return data;
}

definePlugin({
    name: "DisableCameras",
    description: "Disables cameras in a call by default",
    tags: ["Appearance", "Customisation", "Media", "Privacy"],
    authors: [Devs.Joona],

    start() {
        const me = UserStore.getCurrentUser();
        selfId = typeof me?.id === "string" ? me.id : null;
    },

    stop() {
        selfId = null;
    },

    gatewayBefore: {
        READY(data: any) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            return disableSnapshotVideos(data);
        },
        READY_SUPPLEMENTAL: disableSnapshotVideos,
        GUILD_CREATE: disableVideos,
        CALL_CREATE: disableVideos,
        CALL_UPDATE: disableVideos,
        VOICE_STATE_UPDATE: disableVideoInState,
    },
});
