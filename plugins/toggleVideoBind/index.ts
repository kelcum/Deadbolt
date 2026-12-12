const { OptionType, definePlugin, definePluginSettings, gateway, stores, messages, native, ui } = equicord;

const BUTTON_ID = "toggle-video-bind";

const VALID_KEYCODES = new Set([
    "Backspace", "Tab", "Enter", "ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight", "AltLeft", "AltRight", "Pause", "CapsLock",
    "Escape", "Space", "PageUp", "PageDown", "End", "Home", "ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown", "PrintScreen", "Insert",
    "Delete", "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "KeyA", "KeyB", "KeyC",
    "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT",
    "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ", "MetaLeft", "MetaRight", "ContextMenu", "Numpad0", "Numpad1", "Numpad2", "Numpad3",
    "Numpad4", "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9", "NumpadMultiply", "NumpadAdd", "NumpadSubtract", "NumpadDecimal",
    "NumpadDivide", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "NumLock", "ScrollLock",
]);

let selfVideo = false;
let currentGuildId: string | null = null;
let currentChannelId: string | null = null;
let selfMute = false;
let selfDeaf = false;
let removeUserButton: (() => void) | null = null;

function formatBind(): string {
    const parts: string[] = [];
    if (settings.store.reqCtrl) parts.push("Ctrl");
    if (settings.store.reqShift) parts.push("Shift");
    if (settings.store.reqAlt) parts.push("Alt");
    parts.push(settings.store.keyBind || "KeyX");
    return parts.join("+");
}

function hydrateVoiceState(): void {
    const me = stores.me()?.id;
    if (!me) return;
    const vs = stores.voiceState(me);
    if (!vs) return;
    currentGuildId = vs.guild_id ? String(vs.guild_id) : null;
    currentChannelId = vs.channel_id ? String(vs.channel_id) : null;
    selfMute = Boolean(vs.self_mute);
    selfDeaf = Boolean(vs.self_deaf);
    selfVideo = Boolean(vs.self_video);
}

function buttonMeta(): Omit<Equicord.UiSlotMeta, "onClick"> {
    return {
        label: "Video",
        icon: selfVideo ? "icons/Video.svg" : "icons/VideoSlash.svg",
        tooltip: `${selfVideo ? "Disable" : "Enable"} Webcam (${formatBind()})`,
        active: selfVideo,
        color: selfVideo ? "positive" : "default",
    };
}

function refreshButton(): void {
    ui.userArea.update(BUTTON_ID, buttonMeta());
}

function toggleVideo(): { ok: boolean; enabled: boolean; } {
    if (!currentChannelId) hydrateVoiceState();
    if (!currentChannelId) return { ok: false, enabled: selfVideo };
    selfVideo = !selfVideo;
    gateway.send(4, {
        guild_id: currentGuildId,
        channel_id: currentChannelId,
        self_mute: selfMute,
        self_deaf: selfDeaf,
        self_video: selfVideo,
    });
    refreshButton();
    return { ok: true, enabled: selfVideo };
}

const settings = definePluginSettings({
    keyBind: {
        description: "The key to toggle webcam when pressed.",
        type: OptionType.STRING,
        default: "KeyX",
        onChange(value) {
            if (value && !VALID_KEYCODES.has(value)) {
                native.showToast?.(`"${value}" is not a valid key code (e.g. KeyX, F8).`, "warning");
            }
            refreshButton();
        },
    },
    reqCtrl: {
        description: "Require control to be held.",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: refreshButton,
    },
    reqShift: {
        description: "Require shift to be held.",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: refreshButton,
    },
    reqAlt: {
        description: "Require alt to be held.",
        type: OptionType.BOOLEAN,
        default: false,
        onChange: refreshButton,
    },
});

definePlugin({
    name: "ToggleVideoBind",
    description: "Adds a customizable bind to toggle webcam.",
    tags: ["Utility", "Voice"],
    authors: [{ name: "mochie", id: "1043599230247374869" }],
    settings,

    start() {
        hydrateVoiceState();
        removeUserButton = ui.userArea.add(BUTTON_ID, {
            ...buttonMeta(),
            onClick() {
                const res = toggleVideo();
                if (!res.ok) {
                    native.showToast?.("Join a voice channel before toggling video.", "warning");
                } else {
                    native.showToast?.(`Camera ${res.enabled ? "enabled" : "disabled"}.`, "info");
                }
            },
        });
    },

    stop() {
        removeUserButton?.();
        removeUserButton = null;
        selfVideo = false;
        currentGuildId = null;
        currentChannelId = null;
        selfMute = false;
        selfDeaf = false;
    },

    gateway: {
        READY() {
            hydrateVoiceState();
            refreshButton();
        },
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const me = stores.me()?.id;
            if (!me || String(data?.user_id ?? "") !== me) return;
            currentGuildId = data.guild_id ? String(data.guild_id) : null;
            currentChannelId = data.channel_id ? String(data.channel_id) : null;
            selfMute = Boolean(data.self_mute);
            selfDeaf = Boolean(data.self_deaf);
            selfVideo = Boolean(data.self_video);
            refreshButton();
        },
    },

    commands: [
        {
            name: "togglevideo",
            description: "Toggle your webcam video state in the current voice channel",
            usage: "/togglevideo",
            execute(ctx) {
                const res = toggleVideo();
                if (!res.ok) {
                    messages.sendBotMessage(ctx.channelId, "Join a voice channel before toggling video.");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Camera ${res.enabled ? "enabled" : "disabled"}.`);
                return { cancel: true };
            },
        },
    ],
});
