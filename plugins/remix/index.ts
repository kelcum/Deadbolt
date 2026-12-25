import { pickFiles, saveBytes } from "@api/Files";
import { canvas, decode, encodePng, text } from "@api/Images";
import { MessageStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

let session = 0;

async function remix(url?: string) {
    const ticket = ++session;
    try {
        let bytes: Uint8Array;
        if (url) {
            const response = await fetch(url);
            if (!response.ok) throw new Error();
            bytes = await response.bytes();
        } else {
            const files = await pickFiles({ accept: ".jpg,.jpeg,.png,.webp" });
            if (!files?.length) return;
            bytes = files[0].bytes;
        }
        if (ticket !== session) return;
        const [source] = await decode(bytes);
        if (!source || ticket !== session) return;
        let rotation: 0 | 90 | 180 | 270 = 0;
        let mirror = false;
        let zoom = 100;
        let x = 0;
        let y = 0;
        let caption = "";
        let revision = 0;
        let timer: number | undefined;
        let saving = false;

        async function render(preview: boolean) {
            const sideways = rotation === 90 || rotation === 270;
            const w = sideways ? source.height : source.width;
            const h = sideways ? source.width : source.height;
            const scale = preview ? Math.min(1, 400 / w, 240 / h) : 1;
            const width = Math.max(1, Math.round(w * scale));
            const height = Math.max(1, Math.round(h * scale));
            const scaledWidth = Math.round(width * zoom / 100);
            const scaledHeight = Math.round(height * zoom / 100);
            const layers = [{
                image: source, width: scaledWidth, height: scaledHeight,
                x: Math.round((width - scaledWidth) * (100 + x) / 200),
                y: Math.round((height - scaledHeight) * (100 + y) / 200),
                rotate: rotation, flipX: mirror,
            }];
            if (caption.trim()) {
                const label = await text(width, caption.trim(), {
                    size: Math.max(8, Math.round(width / 18)), padding: Math.round(width / 50),
                    color: 0xffffffff, background: 0x151515ff,
                });
                layers.push({ image: label, width, height: label.height, x: 0, y: height - label.height, rotate: 0, flipX: false });
            }
            return canvas(width, height, layers);
        }

        async function refresh() {
            const current = ++revision;
            const frame = await render(true);
            const png = await encodePng(frame);
            if (current !== revision || ticket !== session) return;
            let binary = "";
            for (let i = 0; i < png.length; i += 8192) binary += String.fromCharCode(...png.subarray(i, i + 8192));
            const children: Equicord.UiNode[] = [
                { type: "image", src: "data:image/png;base64," + btoa(binary), width: frame.width, height: frame.height },
                { type: "input", id: "caption", action: "caption", value: caption, placeholder: "Caption" },
            ];
            for (const [id, label, value] of [["zoom", "Zoom", zoom], ["x", "Horizontal", x], ["y", "Vertical", y]] as const) {
                children.push(
                    { type: "text", text: label },
                    { type: "slider", id, action: id, value, markers: id === "zoom" ? [100, 200, 300, 400] : [-100, 0, 100], stickToMarkers: false },
                );
            }
            modal.update({ body: { type: "stack", gap: 6, children } });
        }

        const modal = openModal({
            title: "Remix",
            body: { type: "text", text: "Loading image..." },
            footer: [
                { label: "Rotate", action: "rotate" }, { label: "Mirror", action: "mirror" },
                { label: "Reset", action: "reset" }, { label: "Save PNG", action: "save", variant: "primary" },
            ],
            onClose() {
                if (ticket === session) session++;
                clearTimeout(timer);
            },
            async onAction(action, value) {
                if (ticket !== session || saving) return;
                if (action === "save") {
                    saving = true;
                    try {
                        const output = await encodePng(await render(false));
                        if (ticket === session) await saveBytes("remix.png", output);
                    } catch {
                        showToast?.("Could not save the remix.", "danger");
                    } finally {
                        saving = false;
                    }
                    return;
                }
                if (action === "rotate") rotation = ((rotation + 90) % 360) as typeof rotation;
                if (action === "mirror") mirror = !mirror;
                if (action === "zoom") zoom = Number(value);
                if (action === "x") x = Number(value);
                if (action === "y") y = Number(value);
                if (action === "caption") caption = value ?? "";
                if (action === "reset") {
                    rotation = x = y = 0;
                    mirror = false;
                    zoom = 100;
                    caption = "";
                }
                clearTimeout(timer);
                revision++;
                timer = setTimeout(() => {
                    if (ticket === session) void refresh().catch(() => showToast?.("Could not preview the remix.", "danger"));
                }, 90);
            },
        });
        await refresh();
    } catch {
        if (ticket === session) showToast?.("Could not load this image.", "danger");
    }
}

definePlugin({
    name: "RemixRevived",
    description: "Crop, rotate, mirror and caption images.",
    tags: ["Customisation", "Fun"],
    authors: [EquicordDevs.MrDiamond, EquicordDevs.meowabyte],
    contextMenus: {
        "channel-attach"(children) {
            children.push({ id: "vc-remix", label: "Remix", onClick: () => void remix() });
        },
        message(children, { channelId, messageId, attachmentId }) {
            if (!channelId || !messageId) return;
            const files = MessageStore.getMessage(channelId, messageId)?.attachments ?? [];
            const file = attachmentId ? files.find((f: any) => f.id === attachmentId) : files.length === 1 ? files[0] : undefined;
            if (!file || !/\.(png|jpe?g|webp)$/i.test(file.filename)) return;
            const url = file.proxy_url || file.url;
            if (typeof url !== "string" || !/^https:\/\/(cdn\.discordapp\.com|media\.discordapp\.net)\//i.test(url)) return;
            children.push({ id: "vc-remix", label: "Remix", onClick: () => void remix(url) });
        },
    },
    stop() { session++; },
});
