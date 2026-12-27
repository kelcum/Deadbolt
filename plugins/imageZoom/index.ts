import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { addGatewayListener } from "@api/Gateway";
import { canvas, decode } from "@api/Images";
import { MessageStore, SelectedChannelStore } from "@api/Stores";
import { imageActions } from "@utils/imageActions";
import { imageEditor } from "@utils/imageEditor";
import { showToast } from "@utils/native";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const ZOOM_MARKERS = [1, 5, 10, 20, 30, 40, 50] as const;
const SIZE_MARKERS = [50, 100, 250, 500, 750, 1000] as const;
const SPEED_MARKERS = [0.1, 0.5, 1, 2, 3, 4, 5] as const;

let sessionZoom: number | null = null;
let sessionSize: number | null = null;

function getCurrentZoom(): number {
    return sessionZoom ?? (Number(settings.store.zoom) || 2);
}

function getCurrentSize(): number {
    return sessionSize ?? (Number(settings.store.size) || 100);
}

const settings = definePluginSettings({
    saveZoomValues: {
        onChange() { sessionZoom = sessionSize = null; },
        type: OptionType.BOOLEAN,
        description: "Whether to save zoom and lens size values",
        default: true,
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

const viewer = imageEditor();
let request = 0;

function crop(source: Equicord.ImageFrame, x: number, y: number, side: number): Equicord.ImageFrame {
    const width = Math.min(side, source.width);
    const height = Math.min(side, source.height);
    const left = Math.round((source.width - width) * x / 100);
    const top = Math.round((source.height - height) * y / 100);
    const data = new Uint8Array(width * height * 4);
    for (let row = 0; row < height; row++) {
        const offset = ((top + row) * source.width + left) * 4;
        data.set(source.data.subarray(offset, offset + width * 4), row * width * 4);
    }
    return { width, height, data, delay: 0 };
}

function slider(id: string, value: number, markers: readonly number[]): Equicord.UiNode {
    return { type: "slider", id, action: id, value, markers, stickToMarkers: false };
}

function showLens(frames: Equicord.ImageFrame[]) {
    let hovering = false;
    let inline = true;
    let x = 50;
    let y = 50;
    let index = 0;
    function setZoom(value: number) {
        const zoom = Math.min(50, Math.max(1, Math.round(value * 10) / 10));
        if (settings.store.saveZoomValues) settings.store.zoom = zoom;
        else sessionZoom = zoom;
    }

    function setSize(value: number) {
        const size = Math.max(50, Math.min(1000, Math.round(value)));
        if (settings.store.saveZoomValues) settings.store.size = size;
        else sessionSize = size;
    }

    viewer.open({
        title: "Image Zoom",
        pointer: "hover",
        subscribe(refresh) {
            return addGatewayListener("equicord:wheel", ({ deltaY, shift }: { deltaY: number; shift: boolean }) => {
                if (!hovering || !deltaY) return;
                const step = Math.sign(deltaY) * (settings.store.invertScroll ? -1 : 1) * settings.store.zoomSpeed;
                if (shift) setSize(getCurrentSize() + step * 40);
                else setZoom(getCurrentZoom() + step);
                refresh();
            });
        },
        point(kind, left, top) {
            hovering = kind !== "leave";
            if (!hovering) return false;
            const nextX = Math.round(left * 1000) / 10;
            const nextY = Math.round(top * 1000) / 10;
            if (x === nextX && y === nextY) return false;
            x = nextX;
            y = nextY;
            return true;
        },
        layout(preview) {
            return { type: "stack", gap: 10, children: [
                { type: "row", justify: "center", children: [preview] },
                { type: "text", text: "Scroll to zoom · Shift + scroll to resize the lens", color: "muted" },
                ...this.controls(),
            ] };
        },
        controls() {
            const rows: Equicord.UiNode[] = [
                { type: "row", gap: 8, children: [
                    { type: "button", id: "out", action: "out", label: "Zoom out", variant: "secondary" },
                    { type: "text", text: getCurrentZoom().toFixed(1) + "×" },
                    { type: "button", id: "in", action: "in", label: "Zoom in", variant: "secondary" },
                    { type: "button", id: "center", action: "center", label: "Center", variant: "secondary" },
                    { type: "button", id: "mode", action: "mode", label: inline ? "Lens only" : "Show image", variant: "secondary" },
                ] },
                slider("zoom", getCurrentZoom(), ZOOM_MARKERS),
                { type: "text", text: "Horizontal position" },
                slider("x", x, [0, 50, 100]),
                { type: "text", text: "Vertical position" },
                slider("y", y, [0, 50, 100]),
                { type: "text", text: "Lens size" },
                slider("size", getCurrentSize(), SIZE_MARKERS),
                { type: "switch", id: "square", action: "square", label: "Square lens", value: settings.store.square },
                { type: "switch", id: "nearest", action: "nearest", label: "Nearest neighbour", value: settings.store.nearestNeighbour },
            ];
            if (frames.length > 1) rows.push(
                { type: "text", text: "Frame " + (index + 1) + " of " + frames.length },
                slider("frame", index + 1, [1, frames.length]),
            );
            return [{ type: "scroll", id: "lens-controls", maxHeight: 300, gap: 6, children: rows }];
        },
        change(action, raw) {
            const value = Number(raw);
            if (action === "mode") inline = !inline;
            if (action === "center") x = y = 50;
            if (action === "square") settings.store.square = !settings.store.square;
            if (action === "nearest") settings.store.nearestNeighbour = !settings.store.nearestNeighbour;
            if (action === "in" || action === "out") setZoom(getCurrentZoom() + settings.store.zoomSpeed * (action === "in" ? 1 : -1));
            if (!Number.isFinite(value)) return;
            if (action === "zoom") setZoom(value);
            if (action === "x") x = Math.max(0, Math.min(100, value));
            if (action === "y") y = Math.max(0, Math.min(100, value));
            if (action === "frame") index = Math.max(0, Math.min(frames.length - 1, Math.round(value) - 1));
            if (action === "size") setSize(value);
        },
        async render() {
            const source = frames[index];
            const fit = Math.min(440 / source.width, 360 / source.height);
            const width = Math.max(1, Math.round(source.width * fit));
            const height = Math.max(1, Math.round(source.height * fit));
            const size = Math.min(inline ? Math.min(width, height) : 360, Math.round(getCurrentSize()));
            const side = Math.max(1, Math.round((inline ? size / fit : Math.min(source.width, source.height)) / getCurrentZoom()));
            const left = Math.round(Math.max(0, Math.min(width - size, x * width / 100 - size / 2)));
            const top = Math.round(Math.max(0, Math.min(height - size, y * height / 100 - size / 2)));
            // Anchor the source pixel at the pointer, including at the clamped edges.
            function axis(pointer: number, origin: number, extent: number, pixels: number) {
                if (!inline || pixels <= side) return pointer;
                const under = extent * pointer / 100;
                const start = pixels * pointer / 100 - side * (under - origin) / size;
                return Math.min(100, Math.max(0, start * 100 / (pixels - side)));
            }
            const image = crop(source, axis(x, left, width, source.width), axis(y, top, height, source.height), side);
            const lens = await canvas(size, size, [{
                image, x: 0, y: 0, width: size, height: size, smooth: !settings.store.nearestNeighbour,
            }]);
            if (!settings.store.square) {
                const radius = size / 2;
                for (let row = 0; row < size; row++) {
                    const edge = Math.round(radius - Math.sqrt(radius ** 2 - (row + 0.5 - radius) ** 2));
                    lens.data.fill(0, row * size * 4, (row * size + edge) * 4);
                    lens.data.fill(0, ((row + 1) * size - edge) * 4, (row + 1) * size * 4);
                }
            }
            if (!inline) return lens;
            const rim = [255, 255, 255, 210];
            for (let row = 0; row < size; row++) {
                const radius = size / 2;
                const edge = settings.store.square ? 0 : Math.round(radius - Math.sqrt(radius ** 2 - (row + 0.5 - radius) ** 2));
                const border = row === 0 || row === size - 1 ? Math.ceil(size / 2) : 1;
                for (let col = edge; col < Math.min(size - edge, edge + border); col++) {
                    lens.data.set(rim, (row * size + col) * 4);
                    lens.data.set(rim, ((row + 1) * size - col - 1) * 4);
                }
            }
            return canvas(width, height, [
                { image: source, x: 0, y: 0, width, height },
                { image: lens, x: left, y: top, width: size, height: size },
            ]);
        },
    });
}

async function zoom(url: string) {
    const token = ++request;
    try {
        const response = await fetch(url);
        if (!response.ok) throw new Error("Could not load the image.");
        const frames = await decode(await response.bytes());
        if (!frames.length) throw new Error("No image frames found.");
        if (token === request) showLens(frames);
    } catch (error) {
        if (token === request) showToast?.(String(error), "critical");
    }
}

const imageMenu: NavContextMenuPatchCallback = (children, { channelId, messageId, attachmentId }) => {
    if (!channelId && attachmentId) channelId = SelectedChannelStore.getChannelId() ?? undefined;
    if (!channelId) return;
    const message = messageId ? MessageStore.getMessage(channelId, messageId)
        : attachmentId ? MessageStore.getMessages(channelId).find(msg => msg.attachments?.some((file: { id: string; }) => file.id === attachmentId)) : undefined;
    if (children.flat().some(row => row?.id === "vc-zoom")) return;
    const files = message?.attachments ?? [];
    if (files.length || attachmentId) {
        children.push(...imageActions(files, attachmentId, /\.(png|jpe?g|gif|webp|bmp|avif)$/i, "vc-zoom", "Zoom Image", zoom));
        return;
    }
    const embed = message?.embeds?.length === 1 ? message.embeds[0] : undefined;
    const image = embed?.image ?? embed?.thumbnail;
    const url = image?.proxy_url ?? image?.url;
    if (url?.startsWith("https://")) children.push({ id: "vc-zoom", label: "Zoom Image", onClick: () => void zoom(url) });
};

definePlugin({
    name: "ImageZoom",
    description: "Inspect images and GIF frames with a movable magnifying lens.",
    tags: ["Media", "Utility"],
    searchTerms: ["ImageUtilities"],
    authors: [Devs.Aria],
    isVencord: true,
    settings,
    contextMenus: { "image-context": imageMenu, message: imageMenu },
    stop() {
        request++;
        viewer.close();
        sessionZoom = sessionSize = null;
    },
});
