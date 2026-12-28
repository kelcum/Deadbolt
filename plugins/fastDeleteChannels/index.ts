import { addContextMenuItem } from "@api/ContextMenu";
import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { draw, viewport } from "@api/Overlay";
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
        onChange: disarm,
        type: OptionType.STRING,
        default: "KeyZ",
        isValid: (value: string) => VALID_KEYCODES.has(value),
    },
    reqCtrl: {
        description: "Require control to be held.",
        onChange: disarm,
        type: OptionType.BOOLEAN,
        default: true,
    },
    reqShift: {
        description: "Require shift to be held.",
        onChange: disarm,
        type: OptionType.BOOLEAN,
        default: true,
    },
    reqAlt: {
        description: "Require alt to be held.",
        onChange: disarm,
        type: OptionType.BOOLEAN,
        default: false,
    },
});

const cleanups: (() => void)[] = [];
let removePointer: (() => void) | undefined;
let trash: { id: string; x: number; y: number; } | undefined;

function clearTrash(): void {
    if (trash) draw([]);
    trash = undefined;
}

function disarm(): void {
    removePointer?.();
    removePointer = undefined;
    clearTrash();
}

function modifiersHeld(event: KeyboardEvent | Equicord.SurfacePointerEvent): boolean {
    const { reqCtrl, reqShift, reqAlt } = settings.store;
    return (!reqCtrl || event.ctrlKey) && (!reqShift || event.shiftKey) && (!reqAlt || event.altKey);
}

function trashAt(event: Equicord.SurfacePointerEvent) {
    if (!removePointer || !modifiersHeld(event) || !viewport()) return;
    for (const node of event.composedPath()) {
        if (node.nativeId !== "ch" || !node.nativeKey || !/^\d{16,20}$/.test(node.nativeKey)) continue;
        const { left, right, top, bottom } = node.getBoundingClientRect();
        if (event.clientX < left || event.clientX >= right || event.clientY < top || event.clientY >= bottom) continue;
        if (right - left < 32 || bottom - top < 16) continue;
        const channel = ChannelStore.getChannel(node.nativeKey);
        if (!channel?.guild_id || !PermissionStore.can(PermissionsBits.MANAGE_CHANNELS, channel)) return;
        return { id: node.nativeKey, x: right - 24, y: (top + bottom - 16) / 2, channel };
    }
}

function handleKeydown(event: KeyboardEvent): void {
    if (event.textInputFocused || !modifiersHeld(event)) return disarm();
    if (removePointer || event.code !== settings.store.keyBind || event.repeat) return;
    removePointer = addSurfacePropsProvider("base", () => ({
        onBlurCapture: disarm,
        onMouseLeaveCapture: clearTrash,
        onMouseMoveCapture(event) {
            const target = trashAt(event);
            if (!target || event.buttons) return clearTrash();
            const { id, x, y } = target;
            if (trash?.id === id && trash.x === x && trash.y === y) return;
            clearTrash();
            if (draw([{ x, y, size: 16, color: "#ed4245", icon: "icons/Trash.svg" }])) trash = { id, x, y };
        },
        onMouseDownCapture(event) {
            if (!trash || event.button !== 0 || event.defaultPrevented) return;
            const target = trashAt(event);
            if (!target || target.id !== trash.id || target.x !== trash.x || target.y !== trash.y) return clearTrash();
            const { x, y, id, channel } = target;
            if (event.clientX < x || event.clientX >= x + 16 || event.clientY < y || event.clientY >= y + 16) return;
            event.preventDefault();
            event.stopPropagation();
            clearTrash();
            void RestAPI.del(`/channels/${id}`)
                .then(() => showToast?.(`Deleted #${channel.name ?? id}.`, "success"))
                .catch(() => showToast?.(`Failed to delete #${channel.name ?? id}.`, "critical"));
        },
    }));
}

function handleKeyup(event: KeyboardEvent): void {
    if (event.code === settings.store.keyBind || !modifiersHeld(event)) disarm();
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
            void RestAPI.del(`/channels/${channelId}`)
                .catch(() => showToast?.(`Failed to delete ${label}.`, "critical"));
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
        disarm();
        addKeyListener("keydown", handleKeydown, { passive: true });
        addKeyListener("keyup", handleKeyup, { passive: true });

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
            addContextMenuItem("channel-category-context", { ...menuItem, label: "Fast Delete Category" }),
            addContextMenuItem("thread-context", menuItem),
        );
    },

    stop() {
        disarm();
        removeKeyListener("keydown", handleKeydown);
        removeKeyListener("keyup", handleKeyup);
        while (cleanups.length) cleanups.pop()?.();
    },
});
