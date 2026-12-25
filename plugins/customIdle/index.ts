import { sendGatewayPayload } from "@api/Gateway";
import { dismissNotice, getCurrentNotice, listNotices, showNotice } from "@api/Notices";
import { definePluginSettings } from "@api/Settings";
import { PresenceStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    idleTimeout: {
        description: "Minutes before Discord goes idle (0 to disable auto-idle)",
        type: OptionType.SLIDER,
        markers: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60],
        stickToMarkers: false,
        default: 10,
        restartNeeded: true,
    },
    remainInIdle: {
        description: "When you come back to Discord, remain idle until you confirm you want to go online",
        type: OptionType.BOOLEAN,
        default: true,
        onChange(enabled) {
            if (!enabled) {
                idleSince = null;
                manualOnlineConfirmed = true;
                if (remainNoticeId) {
                    dismissNotice(remainNoticeId);
                    remainNoticeId = null;
                }
            }
        },
    },
});

const BACK_ONLINE_MESSAGE = "Welcome back! Click the button to go online. Click the X to stay idle until reload.";

let manualOnlineConfirmed = false;
let idleSince: number | null = null;
let remainNoticeId: string | null = null;
let pendingIdle: number | undefined;

function resetIdle() {
    clearTimeout(pendingIdle);
    pendingIdle = undefined;
    if (remainNoticeId) dismissNotice(remainNoticeId);
    remainNoticeId = null;
    idleSince = null;
    manualOnlineConfirmed = false;
}

function confirmBackOnline(): void {
    manualOnlineConfirmed = true;
    idleSince = null;
    if (remainNoticeId) {
        dismissNotice(remainNoticeId);
        remainNoticeId = null;
    }
    const current = PresenceStore.getStatus();
    try {
        sendGatewayPayload(3, {
            status: "online",
            since: null,
            activities: Array.isArray(current?.activities) ? current.activities : [],
            afk: false,
        });
    } catch {}
}

definePlugin({
    name: "CustomIdle",
    description: "Allows you to set the time before Discord goes idle (or disable auto-idle)",
    tags: ["Activity", "Customisation"],
    authors: [Devs.newwares],
    isVencord: true,
    settings,

    stop: resetIdle,

    gateway: {
        READY: resetIdle,
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!d || typeof d !== "object") return;
            const timeoutMinutes = Number(settings.store.idleTimeout ?? 10);
            if (timeoutMinutes === 0 && (d.afk === true || (d.status === "idle" && d.since != null))) {
                resetIdle();
                d.afk = false;
                if (d.status === "idle") d.status = "online";
                d.since = null;
                return d;
            }

            if (d.status !== "online" && d.status !== "idle") {
                resetIdle();
                return;
            }

            clearTimeout(pendingIdle);
            pendingIdle = undefined;
            if (d.status === "idle") {
                const now = Date.now();
                const since = typeof d.since === "number" && d.since > 0 && d.since <= now ? d.since : null;
                const remaining = since === null ? 0 : since + timeoutMinutes * 60_000 - now;
                if (since !== null && remaining > 0) {
                    const idle = { ...d };
                    const account = UserStore.getCurrentUser()?.id;
                    pendingIdle = setTimeout(() => {
                        pendingIdle = undefined;
                        if (!account || UserStore.getCurrentUser()?.id !== account) return;
                        const current = PresenceStore.getStatus();
                        if (current?.status === "invisible" || current?.status === "dnd") return;
                        try {
                            sendGatewayPayload(3, { ...idle, activities: current?.activities ?? idle.activities });
                            idleSince = since;
                            manualOnlineConfirmed = false;
                        } catch {}
                    }, remaining);
                    d.status = "online";
                    d.since = null;
                    return d;
                }
                idleSince ??= since ?? now;
                manualOnlineConfirmed = false;
                return;
            }

            // Remain in idle until confirmed
            if (idleSince !== null && d.status === "online") {
                if (!settings.store.remainInIdle) {
                    idleSince = null;
                    if (remainNoticeId) {
                        dismissNotice(remainNoticeId);
                        remainNoticeId = null;
                    }
                    return;
                }
                if (!manualOnlineConfirmed) {
                    d.status = "idle";
                    d.afk = true;
                    d.since = idleSince;
                    const alreadyQueued =
                        getCurrentNotice()?.message === BACK_ONLINE_MESSAGE ||
                        listNotices().some(n => n.message === BACK_ONLINE_MESSAGE);
                    if (!remainNoticeId && !alreadyQueued) {
                        remainNoticeId = showNotice({
                            message: BACK_ONLINE_MESSAGE,
                            buttonText: "Exit idle",
                            color: "DEFAULT",
                            callback: () => confirmBackOnline(),
                        });
                    }
                    return d;
                }
            }
        },
    },
});
