import { pickFiles } from "@api/Files";
import { canvas, decode } from "@api/Images";
import { SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { imageEditor } from "@utils/imageEditor";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const TOOLS = ["crop", "redact", "blur", "draw"] as const;

type Frame = Equicord.ImageFrame;
type Box = { x: number; y: number; width: number; height: number; };

const editor = imageEditor();
let generation = 0;

function layer(image: Frame, x = 0, y = 0, width = image.width, height = image.height, smooth = false) {
    return { image, x, y, width, height, smooth };
}

function solid(rgba: number[]): Frame {
    return { width: 1, height: 1, data: new Uint8Array(rgba), delay: 0 };
}

async function cover(image: Frame, tool: typeof TOOLS[number], { x, y, width, height }: Box) {
    if (tool === "crop") return canvas(width, height, [layer(image, -x, -y)]);
    const layers = [layer(image), layer(solid([0, 0, 0, 255]), x, y, width, height)];
    if (tool === "blur") {
        const region = await canvas(width, height, [layer(image, -x, -y)]);
        const block = Math.max(12, Math.round(image.width / 80));
        const small = await canvas(Math.ceil(width / block), Math.ceil(height / block), [layer(region, 0, 0, Math.ceil(width / block), Math.ceil(height / block), true)]);
        layers.push(layer(small, x, y, width, height, true));
    }
    return canvas(image.width, image.height, layers);
}

function paint({ data, width, height }: Frame, from: [number, number], to: [number, number], size: number, color: string) {
    const rgb = [1, 3, 5].map(at => parseInt(color.slice(at, at + 2), 16));
    const radius = size / 2;
    const steps = Math.max(1, Math.ceil(Math.hypot(to[0] - from[0], to[1] - from[1]) / Math.max(1, radius / 2)));
    for (let step = 0; step <= steps; step++) {
        const cx = from[0] + (to[0] - from[0]) * step / steps;
        const cy = from[1] + (to[1] - from[1]) * step / steps;
        for (let y = Math.max(0, Math.floor(cy - radius)); y < Math.min(height, cy + radius); y++) {
            for (let x = Math.max(0, Math.floor(cx - radius)); x < Math.min(width, cx + radius); x++) {
                if (Math.hypot(x - cx, y - cy) > radius) continue;
                const at = (y * width + x) * 4;
                data[at] = rgb[0];
                data[at + 1] = rgb[1];
                data[at + 2] = rgb[2];
                data[at + 3] = 255;
            }
        }
    }
}

function edit(first: Frame, filename: string) {
    let history = [first];
    let tool: typeof TOOLS[number] = "crop";
    let color = "#ff4545";
    let brush = 8;
    let start: [number, number] | undefined;
    let last: [number, number] = [0, 0];
    let draft: Frame | undefined;
    let selection: Box | undefined;
    let pending: Box | undefined;

    const current = () => history[history.length - 1];
    const commit = (next: Frame) => history = [...history.slice(-3), next];

    editor.open({
        title: "Upload editor",
        filename: `${filename.replace(/\.[^.]+$/, "")}-edited`,
        channelId: SelectedChannelStore.getChannelId() ?? undefined,
        pointer: "drag",
        previewBox: { width: 520, height: 360 },
        point(kind, px, py) {
            const x = Math.round(px * current().width);
            const y = Math.round(py * current().height);
            if (kind === "down") {
                start = last = [x, y];
                selection = undefined;
                if (tool === "draw") {
                    draft = { ...current(), data: current().data.slice() };
                    paint(draft, last, last, brush, color);
                }
                return true;
            }
            if (!start) return false;
            if (draft) {
                paint(draft, last, [x, y], brush, color);
                last = [x, y];
                if (kind === "up") {
                    commit(draft);
                    draft = start = undefined;
                }
                return true;
            }
            const box = { x: Math.min(start[0], x), y: Math.min(start[1], y), width: Math.abs(x - start[0]), height: Math.abs(y - start[1]) };
            selection = box;
            if (kind === "up") {
                start = selection = undefined;
                if (box.width && box.height) pending = box;
            }
            return true;
        },
        controls: () => [],
        layout(preview, disabled) {
            const image = current();
            const button = (id: string, label: string, off = false, variant: "primary" | "secondary" = "secondary"): Equicord.UiNode =>
                ({ type: "button", id, label, action: id, size: "small", variant, disabled: off });
            const children: Equicord.UiNode[] = [
                { type: "text", text: "Edit a local image before attaching it. Nothing is sent automatically.", color: "muted" },
                {
                    type: "row", gap: 6, wrap: true,
                    children: [
                        ...TOOLS.map(t => button(t, t === "redact" ? "Solid redaction" : t[0].toUpperCase() + t.slice(1), false, tool === t ? "primary" : "secondary")),
                        button("rotate", "Rotate 90°"),
                        button("undo", "Undo", history.length < 2),
                    ],
                },
            ];
            if (tool === "draw") children.push(
                { type: "color", id: "color", value: color, action: "color" },
                { type: "slider", id: "brush", value: brush, markers: [2, 32], stickToMarkers: false, action: "brush" },
            );
            children.push(
                { type: "text", size: 12, color: "muted", text: `${image.width} × ${image.height} · Drag on image to ${tool}.${selection ? ` ${selection.width} × ${selection.height}` : ""} For sensitive text use solid redaction, not blur.` },
                { type: "row", justify: "center", align: "center", height: 360, children: [preview] },
                { type: "row", gap: 8, children: [button("save", "Save image", disabled), button("attach", "Attach to chat", disabled, "primary"), button("choose", "Choose image")] },
            );
            return { type: "stack", gap: 10, children };
        },
        change(action, value) {
            start = draft = selection = undefined;
            if (action === "choose") void open();
            if (action === "undo") history = history.slice(0, -1);
            if (action === "color" && /^#[0-9a-f]{6}$/i.test(value ?? "")) color = value!;
            if (action === "brush") brush = Math.min(32, Math.max(2, Number(value) || brush));
            const picked = TOOLS.find(t => t === action);
            if (picked) tool = picked;
            if (action === "rotate") {
                const image = current();
                return canvas(image.height, image.width, [{ ...layer(image, 0, 0, image.height, image.width), rotate: 90 }]).then(next => void commit(next));
            }
        },
        async render() {
            if (pending) {
                const box = pending;
                pending = undefined;
                commit(await cover(current(), tool, box));
            }
            return draft ?? current();
        },
        async preview(image) {
            if (!selection?.width || !selection.height) return image;
            const { x, y, width, height } = selection;
            const line = Math.max(2, Math.round(image.width / 400));
            const blue = solid([0x6f, 0xa8, 0xff, 255]);
            return canvas(image.width, image.height, [
                layer(image),
                layer(blue, x, y, width, line),
                layer(blue, x, y + height - line, width, line),
                layer(blue, x, y, line, height),
                layer(blue, x + width - line, y, line, height),
            ]);
        },
    });
}

async function open() {
    const token = generation;
    try {
        const picked = (await pickFiles({ accept: ".png,.jpg,.jpeg,.webp,.bmp" }))?.[0];
        if (!picked || token !== generation) return;
        const [frame] = await decode(picked.bytes);
        if (token === generation) edit(frame, picked.name);
    } catch {
        showToast?.("Choose a PNG, JPEG, WebP or BMP up to 8 MiB and 4096 pixels a side.", "critical");
    }
}

definePlugin({
    name: "UploadEditor",
    description: "Crop, draw, rotate and redact local images before adding them to Discord's normal upload composer.",
    authors: [DeadboltDevs.Zot],
    tags: ["Media", "Utility"],
    toolboxActions: { "Open upload editor": () => void open() },
    settingsAboutComponent: () => ({ type: "button", id: "upload-editor-open", label: "Open upload editor", action: "open" }),
    onAboutAction: () => void open(),

    stop() {
        generation++;
        editor.close();
    },
});
