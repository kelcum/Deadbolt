import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, native, styles } = equicord;

const ZOOM_MARKERS = [1, 5, 10, 20, 30, 40, 50] as const;
const SIZE_MARKERS = [50, 100, 250, 500, 750, 1000] as const;
const SPEED_MARKERS = [0.1, 0.5, 1, 2, 3, 4, 5] as const;

const cleanups: Array<() => void> = [];
let unregisterStyle: (() => void) | null = null;
let running = false;
let sessionZoom: number | null = null;
let sessionSize: number | null = null;

function getCurrentZoom(): number {
    return sessionZoom ?? (Number(settings.store.zoom) || 2);
}

function getCurrentSize(): number {
    return sessionSize ?? (Number(settings.store.size) || 100);
}

function nextMarker(current: number, markers: readonly number[]): number {
    for (const m of markers) {
        if (m > current + 1e-6) return m;
    }
    return markers[0];
}

function normalizeZoomImageUrl(src: string): string {
    try {
        const imageUrl = new URL(src);
        if (imageUrl.protocol !== "http:" && imageUrl.protocol !== "https:") return src;
        if (imageUrl.pathname.startsWith("/attachments/")) {
            imageUrl.hostname = "cdn.discordapp.com";
        }
        imageUrl.searchParams.set("animated", "true");
        return imageUrl.toString();
    } catch {
        return src;
    }
}

function buildLensCss(): string {
    const size = Math.max(50, Math.min(1000, getCurrentSize()));
    const zoom = Math.max(1, Math.min(50, getCurrentZoom()));
    return `:root {
    --vc-imgzoom-size: ${size}px;
    --vc-imgzoom-zoom: ${zoom};
}
.vc-imgzoom-lens {
    position: absolute;
    inset: 0;
    z-index: 9999;
    border: 2px solid grey;
    margin: -2px;
    border-radius: ${settings.store.square ? "0" : "50%"};
    overflow: hidden;
    cursor: none;
    box-shadow: inset 0 0 10px 2px grey;
    filter: drop-shadow(0 0 2px grey);
    pointer-events: none;
}
.vc-imgzoom-square {
    border-radius: 0;
}
.vc-imgzoom-nearest-neighbor > .vc-imgzoom-image {
    image-rendering: pixelated;
}
.vc-image-metadata {
    position: absolute;
    top: 0;
    right: 0;
    background: rgb(0 0 0 / 60%);
    color: white;
    padding: 4px 8px;
    font-size: 12px;
    z-index: 10;
    pointer-events: none;
}
.vc-image-wrapper {
    position: relative;
    display: inline-block;
}`;
}

function refreshStyle() {
    if (!running) return;
    unregisterStyle?.();
    unregisterStyle = styles.register("vc-image-zoom", buildLensCss());
}

function refreshMenuLabels() {
    if (!running) return;
    ui.contextMenus.update("image-context", "vc-square", {
        label: `Square Lens (${settings.store.square ? "On" : "Off"})`,
    });
    ui.contextMenus.update("image-context", "vc-nearest-neighbour", {
        label: `Nearest Neighbour (${settings.store.nearestNeighbour ? "On" : "Off"})`,
    });
    ui.contextMenus.update("image-context", "vc-zoom", {
        label: `Zoom (${getCurrentZoom().toFixed(1)}x)`,
    });
    ui.contextMenus.update("image-context", "vc-size", {
        label: `Lens Size (${Math.round(getCurrentSize())}px)`,
    });
    ui.contextMenus.update("image-context", "vc-zoom-speed", {
        label: `Zoom Speed (${Number(settings.store.zoomSpeed).toFixed(1)}x)`,
    });
    refreshStyle();
}

const settings = definePluginSettings({
    saveZoomValues: {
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
        onChange: refreshMenuLabels,
    },
    square: {
        type: OptionType.BOOLEAN,
        description: "Make the lens square",
        default: false,
        onChange: refreshMenuLabels,
    },
    zoom: {
        description: "Zoom of the lens",
        type: OptionType.SLIDER,
        markers: ZOOM_MARKERS,
        default: 2,
        onChange() {
            sessionZoom = null;
            refreshMenuLabels();
        },
    },
    size: {
        description: "Radius / Size of the lens",
        type: OptionType.SLIDER,
        markers: SIZE_MARKERS,
        default: 100,
        onChange() {
            sessionSize = null;
            refreshMenuLabels();
        },
    },
    zoomSpeed: {
        description: "How fast the zoom / lens size changes",
        type: OptionType.SLIDER,
        markers: SPEED_MARKERS,
        default: 0.5,
        onChange: refreshMenuLabels,
    },
});

async function extractFirstImageUrl(event: Equicord.UiClickEvent): Promise<string | null> {
    if (typeof event.value === "string" && /^https?:\/\//i.test(event.value)) {
        return normalizeZoomImageUrl(event.value);
    }
    const msg = await getContextMessage(event);
    if (Array.isArray(msg?.attachments)) {
        for (const a of msg.attachments) {
            const url = a?.url || a?.proxy_url;
            if (typeof url === "string" && url) return normalizeZoomImageUrl(url);
        }
    }
    if (Array.isArray(msg?.embeds)) {
        for (const e of msg.embeds) {
            const url = e?.image?.url || e?.thumbnail?.url || e?.video?.url || e?.url;
            if (typeof url === "string" && /^https?:\/\//i.test(url)) return normalizeZoomImageUrl(url);
        }
    }
    return null;
}

definePlugin({
    name: "ImageZoom",
    description: "Lets you zoom in to images and gifs. Use scroll wheel to zoom in and shift + scroll wheel to increase lens radius / size",
    tags: ["Media", "Utility"],
    authors: [{ name: "Syncxv", id: "549244932213309442" }],
    settings,

    start() {
        running = true;
        refreshStyle();
        cleanups.push(
            ui.contextMenus.add("image-context", {
                icon: "icons/GridSquare.svg",
                id: "vc-square",
                label: `Square Lens (${settings.store.square ? "On" : "Off"})`,
                onClick() {
                    settings.store.square = !settings.store.square;
                    refreshMenuLabels();
                    native.showToast?.(`ImageZoom: Square Lens ${settings.store.square ? "enabled" : "disabled"}`, "info");
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/ImageSparkle.svg",
                id: "vc-nearest-neighbour",
                label: `Nearest Neighbour (${settings.store.nearestNeighbour ? "On" : "Off"})`,
                onClick() {
                    settings.store.nearestNeighbour = !settings.store.nearestNeighbour;
                    refreshMenuLabels();
                    native.showToast?.(`ImageZoom: Nearest Neighbour ${settings.store.nearestNeighbour ? "enabled" : "disabled"}`, "info");
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/MagnifyingGlassPlus.svg",
                id: "vc-zoom",
                label: `Zoom (${getCurrentZoom().toFixed(1)}x)`,
                onClick() {
                    const next = nextMarker(getCurrentZoom(), ZOOM_MARKERS);
                    if (settings.store.saveZoomValues) {
                        sessionZoom = null;
                        settings.store.zoom = next;
                    } else {
                        sessionZoom = next;
                    }
                    refreshMenuLabels();
                    native.showToast?.(`ImageZoom: Zoom set to ${next}x`, "info");
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/Maximize.svg",
                id: "vc-size",
                label: `Lens Size (${Math.round(getCurrentSize())}px)`,
                onClick() {
                    const next = nextMarker(getCurrentSize(), SIZE_MARKERS);
                    if (settings.store.saveZoomValues) {
                        sessionSize = null;
                        settings.store.size = next;
                    } else {
                        sessionSize = next;
                    }
                    refreshMenuLabels();
                    native.showToast?.(`ImageZoom: Lens Size set to ${next}px`, "info");
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/Speedometer.svg",
                id: "vc-zoom-speed",
                label: `Zoom Speed (${Number(settings.store.zoomSpeed).toFixed(1)}x)`,
                onClick() {
                    const next = nextMarker(Number(settings.store.zoomSpeed) || 0.5, SPEED_MARKERS);
                    settings.store.zoomSpeed = next;
                    refreshMenuLabels();
                    native.showToast?.(`ImageZoom: Zoom Speed set to ${next}x`, "info");
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/LinkExternalSmall.svg",
                id: "vc-zoom-open",
                label: "Open Full-Resolution Image",
                async onClick(event) {
                    const url = await extractFirstImageUrl(event);
                    if (!url) {
                        native.showToast?.("ImageZoom: no image URL found.", "info");
                        return;
                    }
                    native.openExternal?.(url);
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/Settings.svg",
                id: "vc-image-zoom-settings",
                label: "ImageZoom Settings",
                onClick() {
                    const body = [
                        `Zoom: ${getCurrentZoom()}x (speed: ${settings.store.zoomSpeed}x)`,
                        `Lens Size: ${getCurrentSize()}px (${settings.store.square ? "square" : "circle"})`,
                        `Interpolation: ${settings.store.nearestNeighbour ? "Nearest Neighbour" : "Smooth"}`,
                        `Invert Scroll: ${settings.store.invertScroll ? "ON" : "OFF"} | Save Values: ${settings.store.saveZoomValues ? "ON" : "OFF"}`,
                    ].join("\n");
                    ui.modals.confirm({
                        title: "ImageZoom Settings",
                        body,
                        confirmText: "Reset Zoom Defaults",
                        onConfirm() {
                            sessionZoom = null;
                            sessionSize = null;
                            settings.store.zoom = 2;
                            settings.store.size = 100;
                            settings.store.zoomSpeed = 0.5;
                            settings.store.square = false;
                            settings.store.nearestNeighbour = false;
                            refreshMenuLabels();
                            native.showToast?.("ImageZoom: reset zoom and lens settings to defaults", "success");
                        },
                    });
                },
            }),
        );
    },

    stop() {
        running = false;
        sessionZoom = null;
        sessionSize = null;
        unregisterStyle?.();
        unregisterStyle = null;
        for (const off of cleanups.splice(0)) off();
    },
});
