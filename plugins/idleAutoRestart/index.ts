const { OptionType, definePlugin, definePluginSettings, stores, notices } = equicord;

const CHECK_INTERVAL_MS = 30_000;

let active = false;
let isIdle = false;
let lastActivity = 0;
let notifiedForCurrentIdle = false;
let activeNoticeId: string | null = null;
let intervalId: number | null = null;

function isInVoiceChannel(): boolean {
    const me = stores.me();
    return Boolean(me?.id && stores.voiceState(String(me.id))?.channel_id);
}

function dismissActiveNotice(): void {
    if (activeNoticeId) {
        notices.dismiss(activeNoticeId);
        activeNoticeId = null;
    }
}

function recordActivity(): void {
    lastActivity = Date.now();
    isIdle = false;
    notifiedForCurrentIdle = false;
    dismissActiveNotice();
}

function checkIdle(): void {
    if (!active || !settings.store.isEnabled || notifiedForCurrentIdle) return;
    if (isInVoiceChannel()) return;

    const idleMs = Math.max(1, Number(settings.store.idleMinutes) || 30) * 60_000;
    if (Date.now() - lastActivity >= idleMs) {
        notifiedForCurrentIdle = true;
        activeNoticeId = notices.show({
            color: "INFO",
            message: `IdleAutoRestart: idle for ${settings.store.idleMinutes} minute(s). Please restart Phoenix when ready.`,
            buttonText: "Dismiss",
            callback({ dismiss }) {
                dismiss();
                activeNoticeId = null;
                recordActivity();
            },
        });
    }
}

const settings = definePluginSettings({
    isEnabled: {
        description: "Enable automatic restart after idle",
        type: OptionType.BOOLEAN,
        default: true,
        onChange(enabled) {
            if (!enabled) {
                notifiedForCurrentIdle = false;
                dismissActiveNotice();
            } else if (active) {
                checkIdle();
            }
        },
    },
    idleMinutes: {
        description: "Minutes of inactivity before restarting (when not in VC)",
        type: OptionType.SLIDER,
        markers: [5, 10, 15, 30, 60, 120],
        default: 30,
        onChange() {
            if (active) checkIdle();
        },
    },
});

definePlugin({
    name: "IdleAutoRestart",
    description: "Automatically restarts the client after being idle for a configurable amount of time, but avoids restarting while you are in VC.",
    tags: ["Utility"],
    authors: [{ name: "SteelTech", id: "1344190786476183643" }],
    settings,

    start() {
        active = true;
        recordActivity();
        if (intervalId !== null) clearInterval(intervalId);
        intervalId = setInterval(checkIdle, CHECK_INTERVAL_MS);
    },

    stop() {
        active = false;
        isIdle = false;
        notifiedForCurrentIdle = false;
        dismissActiveNotice();
        if (intervalId !== null) {
            clearInterval(intervalId);
            intervalId = null;
        }
    },

    onBeforeMessageSend() {
        recordActivity();
    },

    onBeforeMessageEdit() {
        recordActivity();
    },

    onBeforeRestRequest(req) {
        if (req.method !== "GET") {
            recordActivity();
        }
    },

    gateway: {
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const myId = stores.me()?.id ? String(stores.me()?.id) : "";
            if (myId && String(data?.user_id ?? "") === myId && data?.channel_id) {
                recordActivity();
            }
        },
    },

    gatewaySend: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (d?.status === "idle" || d?.afk === true) {
                if (!isIdle) {
                    isIdle = true;
                    lastActivity = typeof d.since === "number" && d.since > 0 ? d.since : Date.now();
                    notifiedForCurrentIdle = false;
                }
                checkIdle();
            } else {
                recordActivity();
            }
        },
    },
});
