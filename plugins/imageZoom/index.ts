import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { addGatewayListener } from "@api/Gateway";
import { MessageStore, SelectedChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const ZOOM_MARKERS = [1, 5, 10, 20, 30, 40, 50] as const;
const SIZE_MARKERS = [50, 100, 250, 500, 750, 1000] as const;
const SPEED_MARKERS = [0.1, 0.5, 1, 2, 3, 4, 5] as const;

let sessionZoom: number | null = null;
let sessionSize: number | null = null;

const settings = definePluginSettings({
    saveZoomValues: {
        type: OptionType.BOOLEAN,
        description: "Whether to save zoom and lens size values",
        default: true,
        onChange() {
            sessionZoom = null;
            sessionSize = null;
        },
    },
    invertScroll: {
        type: OptionType.BOOLEAN,
        description: "Invert scroll",
        default: true,
    },
    nearestNeighbour: {
        type: OptionType.BOOLEAN,
        description: "Use Nearest Neighbour Interpolation when scaling images",
        default: false,
    },
    square: {
        type: OptionType.BOOLEAN,
        description: "Make the lens square",
        default: false,
    },
    zoom: {
        description: "Zoom of the lens",
        type: OptionType.SLIDER,
        markers: ZOOM_MARKERS,
        stickToMarkers: false,
        default: 2,
        onChange() {
            sessionZoom = null;
        },
    },
    size: {
        description: "Radius / Size of the lens",
        type: OptionType.SLIDER,
        markers: SIZE_MARKERS,
        stickToMarkers: false,
        default: 100,
        onChange() {
            sessionSize = null;
        },
    },
    zoomSpeed: {
        description: "How fast the zoom / lens size changes",
        type: OptionType.SLIDER,
        markers: SPEED_MARKERS,
        stickToMarkers: false,
        default: 0.5,
    },
});

const imageContextMenuPatch: NavContextMenuPatchCallback = (children, { channelId, messageId, attachmentId }) => {
    if (!channelId && attachmentId) channelId = SelectedChannelStore.getChannelId() ?? undefined;
    if (!channelId) return;
    const message = messageId ? MessageStore.getMessage(channelId, messageId)
        : attachmentId ? MessageStore.getMessages(channelId).find(msg => msg.attachments?.some((file: { id: string; }) => file.id === attachmentId)) : undefined;
    const image = message?.attachments?.find((file: Record<string, any>) =>
        (!attachmentId || file.id === attachmentId) && (file.content_type?.startsWith("image/") || /\.(png|jpe?g|gif|webp|avif)$/i.test(file.filename)))
        ?? (!attachmentId && message?.embeds?.map((embed: Record<string, any>) => embed.image ?? embed.thumbnail).find(Boolean));
    const src = image?.proxy_url || image?.url;
    if (!src || !/^https:\/\//i.test(src)) return;
    children.push([
        {
            id: "vc-zoom",
            label: "Zoom Image",
            onClick() {
                let zoom = sessionZoom ?? settings.store.zoom;
                let size = sessionSize ?? settings.store.size;
                const positions = ["start", "center", "end"] as const;
                let x = 1;
                let y = 1;

                function body(): Equicord.UiNode {
                    const side = Math.min(480, size);
                    const ratio = image.width > 0 && image.height > 0 ? Math.max(0.05, Math.min(20, image.width / image.height)) : 1;
                    const width = Math.round(side * zoom * Math.max(1, ratio));
                    const height = Math.round(side * zoom * Math.max(1, 1 / ratio));
                    return {
                        type: "stack", gap: 10, children: [
                            {
                                type: "row", justify: "center", children: [{
                                    type: "stack", width: side, height: side, overflowHidden: true,
                                    radius: settings.store.square ? 0 : side / 2,
                                    align: positions[x], justify: positions[y],
                                    children: [{
                                        type: "stack", width, height, flexShrink: 0,
                                        children: [{ type: "image", src, width, height }],
                                    }],
                                }],
                            },
                            {
                                type: "row", justify: "center", gap: 6, children: [
                                    { type: "button", id: "left", label: "Left", action: "left", disabled: x === 0 },
                                    { type: "button", id: "right", label: "Right", action: "right", disabled: x === 2 },
                                    { type: "button", id: "up", label: "Up", action: "up", disabled: y === 0 },
                                    { type: "button", id: "down", label: "Down", action: "down", disabled: y === 2 },
                                ],
                            },
                            {
                                type: "row", align: "center", gap: 8, children: [
                                    { type: "text", text: `Zoom (${zoom.toFixed(1)}x)` },
                                    { type: "button", id: "out", label: "-", action: "out" },
                                    { type: "button", id: "in", label: "+", action: "in" },
                                ],
                            },
                            { type: "slider", id: "zoom", value: zoom, markers: ZOOM_MARKERS, stickToMarkers: false, action: "zoom" },
                            { type: "text", text: `Lens Size (${Math.round(size)}px)` },
                            { type: "slider", id: "size", value: size, markers: SIZE_MARKERS, stickToMarkers: false, action: "size" },
                            { type: "text", text: "Zoom Speed" },
                            { type: "slider", id: "speed", value: settings.store.zoomSpeed, markers: SPEED_MARKERS, stickToMarkers: false, action: "speed" },
                        ],
                    };
                }

                function adjust(action: string, value?: string) {
                    const n = action === "in" ? zoom + settings.store.zoomSpeed
                        : action === "out" ? zoom - settings.store.zoomSpeed : Number(value);
                    if ((action === "zoom" || action === "in" || action === "out") && Number.isFinite(n)) {
                        zoom = Math.max(1, Math.min(50, n));
                        if (settings.store.saveZoomValues) settings.store.zoom = zoom;
                        else sessionZoom = zoom;
                    } else if (action === "size" && Number.isFinite(n)) {
                        size = Math.max(50, Math.min(1000, n));
                        if (settings.store.saveZoomValues) settings.store.size = size;
                        else sessionSize = size;
                    } else if (action === "speed" && Number.isFinite(n)) settings.store.zoomSpeed = Math.max(0.1, Math.min(5, n));
                    else if (action === "left") x = Math.max(0, x - 1);
                    else if (action === "right") x = Math.min(2, x + 1);
                    else if (action === "up") y = Math.max(0, y - 1);
                    else if (action === "down") y = Math.min(2, y + 1);
                    modal.update({ body: body() });
                }

                let removeWheel: (() => void) | undefined;
                const modal = openModal({
                    title: "Zoom Image",
                    size: "lg",
                    body: body(),
                    onAction: adjust,
                    onClose() {
                        removeWheel?.();
                    },
                });
                if (!modal.native) return;
                removeWheel = addGatewayListener("equicord:wheel", ({ deltaY, deltaMode, shift }) => {
                    if (!Number.isFinite(deltaY) || !deltaY) return;
                    const delta = deltaY * (deltaMode === 1 ? 100 / 3 : 1) * settings.store.zoomSpeed * (settings.store.invertScroll ? -1 : 1);
                    if (shift) adjust("size", String(size + delta));
                    else adjust("zoom", String(zoom + delta / 100));
                });
            },
        },
        {
            id: "vc-nearest-neighbour",
            label: "Nearest Neighbour",
            checked: settings.store.nearestNeighbour,
            onClick() {
                settings.store.nearestNeighbour = !settings.store.nearestNeighbour;
            },
        },
        {
            id: "vc-square",
            label: "Square Lens",
            checked: settings.store.square,
            onClick() {
                settings.store.square = !settings.store.square;
            },
        },
    ]);
};

definePlugin({
    name: "ImageZoom",
    description: "Scroll to zoom in the image preview. Shift-scroll to resize the lens.",
    tags: ["Media", "Utility"],
    authors: [Devs.Aria],
    isVencord: true,
    settings,

    contextMenus: {
        "image-context": imageContextMenuPatch,
    },

    stop() {
        sessionZoom = null;
        sessionSize = null;
    },
});
