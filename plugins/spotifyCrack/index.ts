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

interface Session {
    activities?: unknown;
    status?: string;
}

let lastSpotifyActivity: Record<string, any> | null = null;
let selfId: string | null = null;

function isSpotifyActivity(a: any): boolean {
    return Boolean(a && a.type === 2 && (String(a.name ?? "").toLowerCase() === "spotify" || a.id === "spotify:1"));
}

function captureSpotify(activities: unknown, idle = false): void {
    if (!Array.isArray(activities)) return;
    const found = activities.find(isSpotifyActivity);
    if (found || !idle) lastSpotifyActivity = found ?? null;
}

definePlugin({
    name: "SpotifyCrack",
    description: "Keeps Spotify activity visible while idle and filters automatic pause requests.",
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
        READY(data: { user?: { id?: string }; sessions?: Session[] }) {
            selfId = data?.user?.id ?? null;
            lastSpotifyActivity = null;
            if (Array.isArray(data?.sessions)) captureSpotify(data.sessions.flatMap(s => s?.activities ?? []));
        },
        SESSIONS_REPLACE(data: Session[] | { sessions?: Session[] }) {
            const sessions = Array.isArray(data) ? data : data?.sessions;
            if (Array.isArray(sessions)) {
                captureSpotify(sessions.flatMap(s => s?.activities ?? []), sessions.some(s => s?.status === "idle"));
            }
        },
        PRESENCE_UPDATE(data: Session & { user?: { id?: string } }) {
            const me = selfId ?? UserStore.getCurrentUser()?.id ?? null;
            if (me && data?.user?.id === me) captureSpotify(data.activities, data.status === "idle");
        },
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!d || typeof d !== "object") return;
            if (d.status === "offline" || d.status === "invisible") {
                lastSpotifyActivity = null;
                return;
            }
            const acts: any[] = Array.isArray(d.activities) ? d.activities : [];
            const spotify = acts.find(isSpotifyActivity);
            if (spotify) {
                lastSpotifyActivity = spotify;
                return;
            }
            const isIdle = d.status === "idle" || d.afk === true;
            const end = lastSpotifyActivity?.timestamps?.end;
            if (typeof end === "number" && end <= Date.now()) lastSpotifyActivity = null;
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
