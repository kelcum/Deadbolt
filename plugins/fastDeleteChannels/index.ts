const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const VALID_KEYCODES = new Set([
    "Backspace", "Tab", "Enter", "ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight", "AltLeft", "AltRight", "Pause", "CapsLock",
    "Escape", "Space", "PageUp", "PageDown", "End", "Home", "ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown", "PrintScreen", "Insert",
    "Delete", "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "KeyA", "KeyB", "KeyC",
    "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT",
    "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ", "MetaLeft", "MetaRight", "ContextMenu", "Numpad0", "Numpad1", "Numpad2", "Numpad3",
    "Numpad4", "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9", "NumpadMultiply", "NumpadAdd", "NumpadSubtract", "NumpadDecimal",
    "NumpadDivide", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "NumLock", "ScrollLock",
]);

const settings = definePluginSettings({
    keyBind: {
        description: "The key to toggle trash when pressed.",
        type: OptionType.STRING,
        default: "KeyZ",
        onChange(value) {
            if (value && !VALID_KEYCODES.has(value)) {
                native.showToast?.(`FastDeleteChannels: "${value}" is not a valid KeyboardEvent.code (e.g. KeyZ).`, "warning");
            }
        },
    },
    reqCtrl: {
        description: "Require control to be held.",
        type: OptionType.BOOLEAN,
        default: true,
    },
    reqShift: {
        description: "Require shift to be held.",
        type: OptionType.BOOLEAN,
        default: true,
    },
    reqAlt: {
        description: "Require alt to be held.",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

const cleanups: (() => void)[] = [];

function handleDeleteContext(event: Equicord.UiClickEvent): void {
    const channelId = event.channelId;
    if (!channelId) {
        native.showToast?.("FastDeleteChannels: no channel in context (use /delchannel <channelId>)", "warning");
        return;
    }
    const ch = stores.channel(channelId);
    if (!ch?.guild_id) {
        native.showToast?.("Select a server channel or thread.", "warning");
        return;
    }
    const label = ch.name ? `#${ch.name} (${channelId})` : channelId;
    ui.modals.confirm({
        title: "Fast Delete Channel",
        body: `Permanently delete channel ${label}? This cannot be undone.`,
        confirmText: "Delete Channel",
        onConfirm() {
            void RestAPI.del(`/channels/${channelId}`)
                .then(() => {
                    native.showToast?.(`FastDeleteChannels: deleted ${label}`, "success");
                })
                .catch(() => {
                    native.showToast?.(`FastDeleteChannels: failed to delete ${label}`, "danger");
                });
        },
    });
}

definePlugin({
    name: "FastDeleteChannels",
    description: "Adds a trash icon to delete channels",
    tags: ["Servers", "Utility"],
    authors: [{ name: "thororen", id: "848339671629299742" }],
    settings,

    start() {
        const menuItem = {
            icon: "icons/Trash.svg",
            id: "vc-fast-delete-channel",
            label: "Fast Delete Channel",
            danger: true,
            onClick: handleDeleteContext,
        };
        cleanups.push(
            ui.contextMenus.add("channel-context", menuItem),
            ui.contextMenus.add("channel-category-context", menuItem),
            ui.contextMenus.add("thread-context", menuItem),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "delchannel",
            description: "Quickly delete a channel by ID via Discord REST API",
            usage: "/delchannel <channelId>",
            execute(ctx) {
                const channelId = (ctx.args[0] || "").trim().replace(/[<#>]/g, "");
                if (!/^\d+$/.test(channelId) || !stores.channel(channelId)?.guild_id) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /delchannel <channelId>");
                    return { cancel: true };
                }
                void RestAPI.del(`/channels/${channelId}`)
                    .then(() => {
                        messages.sendBotMessage(ctx.channelId, `FastDeleteChannels: deleted channel ${channelId}.`);
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `FastDeleteChannels: failed to delete channel ${channelId}.`);
                    });
                return { cancel: true };
            },
        },
    ],
});
