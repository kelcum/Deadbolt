import { addContextMenuItem } from "@api/ContextMenu";
import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, PermissionStore } from "@api/Stores";
import { addSurfacePropsProvider } from "@api/SurfaceClasses";
import { Devs, PermissionsBits } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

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
        isValid: (value: string) => VALID_KEYCODES.has(value),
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
let armed = false;

function matchesBind(e: KeyboardEvent): boolean {
    const { keyBind, reqCtrl, reqShift, reqAlt } = settings.store;
    return e.code === keyBind
        && (!reqCtrl || e.ctrlKey)
        && (!reqShift || e.shiftKey)
        && (!reqAlt || e.altKey);
}

function handleKeydown(e: KeyboardEvent): void {
    if (e.textInputFocused) {
        armed = false;
        return;
    }
    if (matchesBind(e)) armed = true;
}

function handleKeyup(e: KeyboardEvent): void {
    const { keyBind, reqCtrl, reqShift, reqAlt } = settings.store;
    if (
        e.code === keyBind
        || (reqCtrl && !e.ctrlKey)
        || (reqShift && !e.shiftKey)
        || (reqAlt && !e.altKey)
    ) {
        armed = false;
    }
}

function channelAt(path: Equicord.SurfaceElement[], x: number, y: number): Record<string, any> | undefined {
    for (const node of path) {
        if (node.nativeId !== "ch" || !node.nativeKey || !/^\d{16,20}$/.test(node.nativeKey)) continue;
        const rect = node.getBoundingClientRect();
        if (x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom) continue;
        const ch = ChannelStore.getChannel(node.nativeKey);
        if (ch?.guild_id) return ch;
    }
    return undefined;
}

function handleDeleteContext(event: Equicord.UiClickEvent): void {
    const channelId = event.channelId;
    const ch = channelId ? ChannelStore.getChannel(channelId) : undefined;
    if (!channelId || !ch?.guild_id || !PermissionStore.can(PermissionsBits.MANAGE_CHANNELS, ch)) return;
    const label = ch.name ? `#${ch.name} (${channelId})` : channelId;
    confirmAction({
        title: "Fast Delete Channel",
        body: `Permanently delete channel ${label}? This cannot be undone.`,
        confirmText: "Delete Channel",
        onConfirm() {
            void RestAPI.del(`/channels/${channelId}`);
        },
    });
}

definePlugin({
    name: "FastDeleteChannels",
    description: "Adds a trash icon to delete channels",
    tags: ["Servers", "Utility"],
    authors: [Devs.thororen],
    settings,

    start() {
        armed = false;
        addKeyListener("keydown", handleKeydown, { passive: true });
        addKeyListener("keyup", handleKeyup, { passive: true });
        cleanups.push(
            addSurfacePropsProvider("base", () => ({
                onMouseDownCapture(event) {
                    if (!armed || event.button !== 0 || event.defaultPrevented) return;
                    const { reqCtrl, reqShift, reqAlt } = settings.store;
                    if ((reqCtrl && !event.ctrlKey) || (reqShift && !event.shiftKey) || (reqAlt && !event.altKey)) {
                        armed = false;
                        return;
                    }
                    const ch = channelAt(event.composedPath(), event.clientX, event.clientY);
                    if (!ch || !PermissionStore.can(PermissionsBits.MANAGE_CHANNELS, ch)) return;
                    event.preventDefault();
                    event.stopPropagation();
                    void RestAPI.del(`/channels/${ch.id}`)
                        .then(() => showToast?.(`Deleted #${ch.name ?? ch.id}.`, "success"))
                        .catch(() => showToast?.(`Failed to delete #${ch.name ?? ch.id}.`, "critical"));
                },
            })),
        );

        const menuItem = {
            icon: "icons/Trash.svg",
            id: "vc-fast-delete-channel",
            label: "Fast Delete Channel",
            danger: true,
            render: ({ channelId }: Equicord.ContextMenuContext) => {
                const ch = channelId ? ChannelStore.getChannel(channelId) : undefined;
                return ch?.guild_id && PermissionStore.can(PermissionsBits.MANAGE_CHANNELS, ch) ? {} : null;
            },
            onClick: handleDeleteContext,
        };
        cleanups.push(
            addContextMenuItem("channel-context", menuItem),
            addContextMenuItem("channel-category-context", menuItem),
            addContextMenuItem("thread-context", menuItem),
        );
    },

    stop() {
        armed = false;
        removeKeyListener("keydown", handleKeydown);
        removeKeyListener("keyup", handleKeyup);
        while (cleanups.length) cleanups.pop()?.();
    },
});
