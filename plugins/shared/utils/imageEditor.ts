import { attachImage, saveBytes } from "@api/Files";
import { canvas, encodeGif, encodePng } from "@api/Images";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";

interface Editor {
    title: string;
    filename?: string;
    channelId?: string;
    previewBox?: { width: number; height: number };
    pointer?: "drag" | "hover";
    subscribe?(refresh: () => void): () => void;
    point?(kind: string, x: number, y: number): boolean;
    controls(): Equicord.UiNode[];
    change(action: string, value?: string): void | Promise<void>;
    preview?(frame: Equicord.ImageFrame): Promise<Equicord.ImageFrame>;
    render(): Promise<Equicord.ImageFrame>;
    gif?(): boolean;
    size?: "md" | "lg";
    layout?(preview: Equicord.UiNode, disabled: boolean, confirming: boolean): Equicord.UiNode;
    destinationAction?(action: string, value: string | undefined, redraw: () => void): void;
    send?(filename: string, data: Uint8Array, active: () => boolean): Promise<void>;
}

export function editorButton(button: Extract<Equicord.UiNode, { type: "button" }>): Equicord.UiNode {
    return { type: "stack", width: 1, flexGrow: 1, children: [button] };
}

export function imageEditor() {
    let current: Equicord.CustomModalHandle | undefined;
    let dispose: (() => void) | undefined;

    function close() {
        dispose?.();
        dispose = undefined;
        current?.close();
        current = undefined;
    }

    function open(editor: Editor) {
        // Native open replaces the previous modal. A queued close could dismiss its replacement.
        dispose?.();
        dispose = undefined;
        current = undefined;
        let frame: Equicord.ImageFrame | undefined;
        let preview: Equicord.UiNode | undefined;
        let rendering = false;
        let saving = false;
        let confirming = false;
        let revision = 0;
        let pendingPoint = false;
        let error = "";

        function body(): Equicord.UiNode {
            const image: Equicord.UiNode = preview ?? { type: "text", text: error || "Preparing preview…", color: error ? "danger" : "muted" };
            if (editor.layout) return editor.layout(image, !frame || saving, confirming);
            const actions: Equicord.UiNode[] = [];
            if (editor.filename) {
                actions.push(editorButton({ type: "button", id: "save", label: editor.gif?.() ? "Save GIF" : "Save PNG", action: "save", disabled: !frame || saving, variant: editor.channelId ? "secondary" : "primary" }));
                if (editor.channelId && attachImage) actions.push(editorButton({ type: "button", id: "attach", label: "Add to draft", action: "attach", disabled: !frame || saving }));
            }
            return {
                type: "stack", gap: 10,
                children: [
                    editor.previewBox ? { type: "row" as const, justify: "center" as const, align: "center" as const, height: editor.previewBox.height, children: [image] } : image,
                    ...editor.controls(),
                    ...(actions.length ? [{ type: "row" as const, gap: 8, children: actions }] : []),
                ],
            };
        }

        async function refresh(point = false) {
            if (point && rendering) { pendingPoint = true; return; }
            revision++;
            frame = undefined;
            if (!editor.layout && !editor.pointer) preview = undefined;
            error = "";
            if (!point) modal.update({ body: body() });
            if (rendering) return;
            rendering = true;
            while (current === modal) {
                const token = revision;
                try {
                    const output = await editor.render();
                    const result = editor.preview ? await editor.preview(output) : output;
                    if (current !== modal || token !== revision) continue;
                    const box = editor.previewBox;
                    const scale = box ? Math.min(box.width / result.width, box.height / result.height) : Math.min(1, 440 / result.width, (editor.filename ? 250 : 360) / result.height);
                    const width = Math.max(1, Math.round(result.width * scale));
                    const height = Math.max(1, Math.round(result.height * scale));
                    const small = scale >= 1 ? result : await canvas(width, height, [{ image: result, x: 0, y: 0, width, height }]);
                    const png = await encodePng(small);
                    if (current !== modal || token !== revision) continue;
                    const src = modal.previewPng(png);
                    if (src) preview = { type: "image", src, width, height, pointer: editor.pointer };
                    else error = "Preview unavailable";
                    frame = output;
                } catch (e) {
                    if (current !== modal || token !== revision) continue;
                    preview = undefined;
                    error = String(e);
                }
                if (pendingPoint) {
                    pendingPoint = false;
                    frame = undefined;
                    modal.update({ body: body() });
                    continue;
                }
                modal.update({ body: body() });
                break;
            }
            rendering = false;
        }

        function redraw() {
            if (current === modal && confirming) modal.update({ body: body() });
        }

        const modal = openModal({
            title: editor.title, size: editor.size ?? "lg", body: body(),
            async onAction(action, value) {
                if (current !== modal || saving) return;
                if (editor.send && (action === "send" || action === "cancel")) {
                    if (!frame) return;
                    editor.destinationAction?.(action, value, redraw);
                    confirming = action === "send";
                    modal.update({ body: body() });
                    return;
                }
                const sending = action === "confirm" && confirming && !!editor.send;
                if (confirming && !sending) {
                    editor.destinationAction?.(action, value, redraw);
                    modal.update({ body: body() });
                    return;
                }
                if (action === "image-pointer") {
                    const [kind, x, y] = (value ?? "").split(",");
                    if (Number(x) >= 0 && Number(x) <= 1 && Number(y) >= 0 && Number(y) <= 1
                        && editor.point?.(kind, Number(x), Number(y))) void refresh(true);
                    return;
                }
                if (!sending && action !== "save" && action !== "attach") {
                    try {
                        const change = editor.change(action, value);
                        if (change) await change;
                    } catch (e) {
                        if (current === modal) showToast?.(String(e), "critical");
                        return;
                    }
                    if (current !== modal) return;
                    void refresh();
                    return;
                }
                if (!frame || !editor.filename) return;
                saving = true;
                modal.update({ body: body() });
                try {
                    const gif = editor.gif?.();
                    const bytes = gif ? await encodeGif([frame]) : await encodePng(frame);
                    if (current !== modal) return;
                    const name = editor.filename + (gif ? ".gif" : ".png");
                    if (sending && editor.send) await editor.send(name, bytes, () => current === modal);
                    else if (action === "attach") {
                        if (!editor.channelId || !attachImage || !await attachImage(editor.channelId, bytes)) return;
                    } else if (!await saveBytes(name, bytes)) return;
                    if (current === modal) close();
                } catch (e) {
                    if (current === modal) showToast?.(String(e), "critical");
                } finally {
                    saving = false;
                    if (current === modal) modal.update({ body: body() });
                }
            },
            onClose() {
                if (current !== modal) return;
                dispose?.();
                dispose = undefined;
                current = undefined;
            },
        });
        if (!modal.native) return;
        current = modal;
        const unsubscribe = editor.subscribe?.(() => { if (current === modal) void refresh(true); });
        dispose = () => {
            unsubscribe?.();
            editor.destinationAction?.("cancel", undefined, redraw);
        };
        void refresh();
    }

    return { open, close };
}

export function grayscale(image: Equicord.ImageFrame) {
    const data = image.data.slice();
    for (let i = 0; i < data.length; i += 4) {
        const luma = Math.round(0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2]);
        data[i] = data[i + 1] = data[i + 2] = luma;
    }
    return { ...image, data };
}
