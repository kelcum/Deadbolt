import { definePluginSettings } from "@api/Settings";
import { PresenceStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    noSpotifyAutoPause: {
        description: "Disable Spotify auto-pause",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    keepSpotifyActivityOnIdle: {
        description: "Keep Spotify activity playing when idling",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
});

let lastSpotifyActivity: Record<string, any> | null = null;
let selfId: string | null = null;

function isSpotifyActivity(a: any): boolean {
    return Boolean(a && a.type === 2 && (String(a.name ?? "").toLowerCase() === "spotify" || a.id === "spotify:1"));
}

function captureSpotify(activities: unknown): void {
    if (!Array.isArray(activities)) return;
    const found = activities.find(isSpotifyActivity);
    if (found) lastSpotifyActivity = found;
}

definePlugin({
    name: "SpotifyCrack",
    description: "Free listen along, no auto-pausing in voice chat, and allows activity to continue playing when idling",
    tags: ["Media", "Utility", "Activity"],
    authors: [Devs.Cyn, Devs.Nuckyz],
    isVencord: true,
    settings,

    start() {
        selfId = UserStore.getCurrentUser()?.id ?? null;
        captureSpotify(PresenceStore.getStatus()?.activities);
    },

    stop() {
        selfId = null;
        lastSpotifyActivity = null;
    },

    gateway: {
        READY(data: { user?: { id?: string }; sessions?: { activities?: unknown }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.sessions)) {
                for (const s of data.sessions) captureSpotify(s?.activities);
            }
        },
        SESSIONS_REPLACE(data: { activities?: unknown }[] | { sessions?: { activities?: unknown }[] }) {
            const sessions = Array.isArray(data) ? data : data?.sessions;
            if (Array.isArray(sessions)) {
                for (const s of sessions) captureSpotify(s?.activities);
            }
        },
        PRESENCE_UPDATE(data: { user?: { id?: string }; activities?: unknown }) {
            const me = selfId ?? UserStore.getCurrentUser()?.id ?? null;
            if (me && data?.user?.id === me) captureSpotify(data.activities);
        },
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!d || typeof d !== "object") return;
            const acts: any[] = Array.isArray(d.activities) ? d.activities : [];
            const spotify = acts.find(isSpotifyActivity);
            if (spotify) {
                lastSpotifyActivity = spotify;
                return;
            }
            const isIdle = d.status === "idle" || d.afk === true;
            if (settings.store.keepSpotifyActivityOnIdle && lastSpotifyActivity && isIdle) {
                d.activities = [...acts, lastSpotifyActivity];
                return d;
            }
            if (!isIdle) {
                lastSpotifyActivity = null;
            }
        },
    },

    onBeforeRestRequest(req) {
        if (settings.store.noSpotifyAutoPause && req.url.includes("/spotify") && req.url.includes("/pause")) {
            return { cancel: true };
        }
    },
});
