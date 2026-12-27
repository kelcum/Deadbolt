import { attachImage, draftUploads } from "@api/Files";
import { canvas, decode, encodePng } from "@api/Images";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

interface Point {
    x: number;
    y: number;
}

interface Box extends Point {
    w: number;
    h: number;
}

const PREVIEW_WIDTH = 480;
const PREVIEW_HEIGHT = 340;

const settings = definePluginSettings({
    coverStyle: {
        type: OptionType.SELECT,
        description: "How the parts you hide get covered.",
        options: [
            { label: "Blur", value: "blur", default: true },
            { label: "Pixelate", value: "pixelate" },
            { label: "Solid black box", value: "solid" },
        ],
    },
});

let modal: Equicord.CustomModalHandle | undefined;

const boxOf = (a: Point, b: Point): Box => ({ x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) });

function crop(image: Equicord.ImageFrame, { x, y, w, h }: Box) {
    return canvas(w, h, [{ image, x: -x, y: -y, width: image.width, height: image.height }]);
}

async function covered(image: Equicord.ImageFrame, box: Box) {
    const { w, h } = box;
    if (settings.store.coverStyle === "solid") {
        const black = { width: 1, height: 1, data: new Uint8Array([0, 0, 0, 255]), delay: 0 };
        return canvas(w, h, [{ image: black, x: 0, y: 0, width: w, height: h }]);
    }
    const pixelate = settings.store.coverStyle === "pixelate";
    const block = Math.max(8, Math.round(Math.max(image.width, image.height) / (pixelate ? 80 : 60)));
    const width = Math.ceil(w / block);
    const height = Math.ceil(h / block);
    const small = await canvas(width, height, [{ image: await crop(image, box), x: 0, y: 0, width, height, smooth: true }]);
    return canvas(w, h, [{ image: small, x: 0, y: 0, width: w, height: h, smooth: !pixelate }]);
}

async function cover(image: Equicord.ImageFrame, box: Box) {
    const patch = await covered(image, box);
    const data = image.data.slice();
    for (let row = 0; row < box.h; row++) {
        data.set(patch.data.subarray(row * box.w * 4, (row + 1) * box.w * 4), ((box.y + row) * image.width + box.x) * 4);
    }
    return { ...image, data };
}

async function added(channelId: string, before: Set<string>) {
    for (let tries = 0; tries < 20; tries++) {
        const upload = (await draftUploads.list(channelId)).find(({ id }) => !before.has(id));
        if (upload) return upload.id;
        await new Promise<void>(resolve => { setTimeout(resolve, 150); });
    }
    throw new Error("Discord did not take the edited image.");
}

async function replaceUpload(channelId: string, uploadId: string, image: Equicord.ImageFrame) {
    const uploads = await draftUploads.list(channelId);
    const index = uploads.findIndex(({ id }) => id === uploadId);
    if (index === -1) throw new Error("That attachment is no longer in the draft.");
    const { filename, description, spoiler } = uploads[index];
    if (!await attachImage?.(channelId, await encodePng(image))) throw new Error("The edited image could not be added.");
    const id = await added(channelId, new Set(uploads.map(upload => upload.id)));
    try {
        await draftUploads.edit(channelId, id, { filename: `${filename.replace(/\.[^.]*$/, "")}.png`, description, spoiler });
        await draftUploads.move(channelId, id, index);
        await draftUploads.remove(channelId, uploadId);
    } catch (error) {
        await draftUploads.remove(channelId, id);
        throw error;
    }
}

async function openEditor(channelId: string, uploadId: string) {
    let opened: Equicord.ImageFrame | undefined;
    try {
        [opened] = await decode(await draftUploads.bytes(channelId, uploadId));
    } catch (error) {
        console.error("[PasteCrop] Could not open the image", error);
    }
    if (!opened) {
        showToast?.("This image could not be opened.", "critical");
        return;
    }

    const history = [opened];
    let tool: "hide" | "crop" = "hide";
    let start: Point | undefined;
    let box: Box | undefined;
    let small: Equicord.ImageFrame | undefined;
    let preview: Equicord.UiNode = { type: "text", text: "Preparing preview…", color: "muted" };
    let busy = false;
    let drawing = false;
    let stale = false;

    const current = () => history[history.length - 1];
    const usable = () => box && box.w >= 4 && box.h >= 4;

    function body(): Equicord.UiNode {
        return {
            type: "stack",
            gap: 10,
            children: [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "button", id: "paste-crop-hide", label: "Hide", action: "hide", size: "small", variant: tool === "hide" ? "primary" : "secondary", disabled: busy },
                        { type: "button", id: "paste-crop-crop", label: "Crop", action: "crop", size: "small", variant: tool === "crop" ? "primary" : "secondary", disabled: busy },
                        { type: "button", id: "paste-crop-undo", label: "Undo", action: "undo", size: "small", variant: "secondary", disabled: busy || history.length < 2 },
                        ...(usable() ? [{ type: "button" as const, id: "paste-crop-apply", label: "Apply", action: "apply", size: "small" as const, variant: "secondary" as const, disabled: busy }] : []),
                    ],
                },
                { type: "text", text: tool === "crop" ? "Drag over the part you want to keep." : "Drag over anything you want to hide.", color: "muted" },
                { type: "row", justify: "center", align: "center", height: PREVIEW_HEIGHT, children: [preview] },
            ],
        };
    }

    const footer = (): Equicord.CustomModalFooterButton[] => [
        { label: "Cancel", action: "cancel", variant: "secondary" },
        { label: "Save", action: "save", variant: "primary", disabled: busy || history.length < 2 },
    ];

    const redraw = () => editor.update({ body: body(), footer: footer() });

    function outlined({ width, height, data: source }: Equicord.ImageFrame) {
        const data = source.slice();
        if (box) {
            const image = current();
            const left = Math.round(box.x / image.width * (width - 1));
            const right = Math.round((box.x + box.w) / image.width * (width - 1));
            const top = Math.round(box.y / image.height * (height - 1));
            const bottom = Math.round((box.y + box.h) / image.height * (height - 1));
            for (let y = 0; y < height; y++) {
                for (let x = 0; x < width; x++) {
                    const inside = x >= left && x <= right && y >= top && y <= bottom;
                    const at = (y * width + x) * 4;
                    if (inside && (x === left || x === right || y === top || y === bottom)) data.set([255, 255, 255, 255], at);
                    else if (inside === (tool === "hide")) {
                        data[at] >>= 1;
                        data[at + 1] >>= 1;
                        data[at + 2] >>= 1;
                    }
                }
            }
        }
        return { width, height, data, delay: 0 };
    }

    async function draw() {
        stale = true;
        if (drawing) return;
        drawing = true;
        try {
            while (stale && modal === editor) {
                stale = false;
                const image = current();
                const scale = Math.min(1, PREVIEW_WIDTH / image.width, PREVIEW_HEIGHT / image.height);
                const width = Math.max(1, Math.round(image.width * scale));
                const height = Math.max(1, Math.round(image.height * scale));
                small ??= await canvas(width, height, [{ image, x: 0, y: 0, width, height, smooth: true }]);
                const png = await encodePng(outlined(small));
                if (modal !== editor) return;
                const src = editor.previewPng(png);
                if (src) preview = { type: "image", src, width, height, pointer: "drag" };
                redraw();
            }
        } catch (error) {
            console.error("[PasteCrop] Could not draw the preview", error);
            preview = { type: "text", text: "Preview unavailable", color: "danger" };
            redraw();
        } finally {
            drawing = false;
        }
    }

    async function apply() {
        const area = box;
        const wanted = usable();
        start = box = undefined;
        if (area && wanted) {
            busy = true;
            redraw();
            try {
                history.push(await (tool === "crop" ? crop : cover)(current(), area));
                small = undefined;
            } catch (error) {
                console.error("[PasteCrop] Could not edit the image", error);
                showToast?.("Could not edit the image.", "critical");
            }
            busy = false;
        }
        void draw();
    }

    async function save() {
        busy = true;
        redraw();
        try {
            await replaceUpload(channelId, uploadId, current());
            editor.close();
        } catch (error) {
            console.error("[PasteCrop] Could not save the edited image", error);
            showToast?.("Could not save the edited image.", "critical");
            busy = false;
            redraw();
        }
    }

    function pointer(value: string) {
        const [kind, x, y] = value.split(",");
        const image = current();
        const at = { x: Math.round(Number(x) * image.width), y: Math.round(Number(y) * image.height) };
        if (kind === "down") {
            start = at;
            box = undefined;
        } else if (!start) return;
        else box = boxOf(start, at);
        if (kind === "up") void apply();
        else void draw();
    }

    const editor = openModal({
        title: "Crop or hide",
        size: "lg",
        body: body(),
        footer: footer(),
        onAction(action, value) {
            if (action === "cancel") return void editor.close();
            if (busy || modal !== editor) return;
            if (action === "image-pointer") return pointer(value ?? "");
            if (action === "save") return void save();
            if (action === "apply") return void apply();
            if (action === "undo") {
                history.pop();
                small = undefined;
            } else if (action === "hide" || action === "crop") tool = action;
            start = box = undefined;
            void draw();
        },
        onClose() {
            if (modal === editor) modal = undefined;
        },
    });
    modal = editor;
    void draw();
}

definePlugin({
    name: "PasteCrop",
    description: "Adds a crop button to images waiting to be sent, so you can trim a pasted screenshot or blur out private parts before it uploads.",
    authors: [DeadboltDevs.K3],
    tags: ["Privacy", "Media"],
    settings,
    stop() {
        modal?.close();
        modal = undefined;
    },
    gateway: {
        "equicord:crop-upload"({ channelId, uploadId }: { channelId: string; uploadId: string; }) {
            void openEditor(channelId, uploadId);
        },
    },
});
