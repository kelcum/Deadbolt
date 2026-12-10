const { OptionType, definePlugin, definePluginSettings, stores, notices, messages, native } = equicord;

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
            type: "INFO",
            message: `IdleAutoRestart: idle for ${settings.store.idleMinutes} minute(s). Please restart Phoenix when ready.`,
            buttonText: "Dismiss",
            onOkClick() {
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

    commands: [
        {
            name: "idleautorestart",
            description: "Toggle or inspect IdleAutoRestart status",
            usage: "/idleautorestart [toggle|status|reset]",
            execute(ctx) {
                const sub = (ctx.args[0] || "status").trim().toLowerCase();
                if (sub === "toggle") {
                    settings.store.isEnabled = !settings.store.isEnabled;
                    const label = settings.store.isEnabled ? "Enabled" : "Disabled";
                    native.showToast?.(`IdleAutoRestart: ${label}`, "info");
                    messages.sendBotMessage(ctx.channelId, `IdleAutoRestart is now ${label.toLowerCase()}.`);
                    return { cancel: true };
                }
                if (sub === "reset") {
                    recordActivity();
                    messages.sendBotMessage(ctx.channelId, "IdleAutoRestart: idle timer reset.");
                    return { cancel: true };
                }
                const idleSec = Math.max(0, Math.floor((Date.now() - lastActivity) / 1000));
                const inVc = isInVoiceChannel() ? "yes (restart paused)" : "no";
                messages.sendBotMessage(
                    ctx.channelId,
                    `IdleAutoRestart: ${settings.store.isEnabled ? "enabled" : "disabled"} | threshold: ${settings.store.idleMinutes}m | inactive: ${idleSec}s | in VC: ${inVc}`,
                );
                return { cancel: true };
            },
        },
    ],
});
