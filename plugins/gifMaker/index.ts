import { saveBytes } from "@api/Files";
import { canvas, decode, encodeGif, encodePng, text } from "@api/Images";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { MessageStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    lastWidth: {
        type: OptionType.NUMBER,
        default: 256,
        hidden: true,
        description: "",
    },
    lastHeight: {
        type: OptionType.NUMBER,
        default: 256,
        hidden: true,
        description: "",
    },
    lastCaptionMode: {
        type: OptionType.STRING,
        default: "none",
        hidden: true,
        description: "",
    },
    lastCaptionText: {
        type: OptionType.STRING,
        default: "",
        hidden: true,
        description: "",
    },
    lastCaptionSize: {
        type: OptionType.NUMBER,
        default: 40,
        hidden: true,
        description: "",
    },
    lastFontFamily: {
        type: OptionType.STRING,
        default: "Arial",
        hidden: true,
        description: "",
    },
    lastBubbleTipBase: {
        type: OptionType.NUMBER,
        default: 0.1,
        hidden: true,
        description: "",
    },
    maxWidth: {
        type: OptionType.NUMBER,
        default: 1024,
        description: "Maximum auto-fit width.",
    },
    maxHeight: {
        type: OptionType.NUMBER,
        default: 576,
        description: "Maximum auto-fit height.",
    },
});

const makeGif: Equicord.NavContextMenuPatchCallback = (children, { channelId, messageId, attachmentId, emojiId }) => {
    if (!channelId || !messageId || emojiId) return;
    const message = MessageStore.getMessage(channelId, messageId);
    const attachment = message?.attachments?.find((file: Record<string, string>) =>
        (!attachmentId || file.id === attachmentId) && (file.content_type
            ? /^image\/(png|jpeg|webp|gif)(?:;|$)/i.test(file.content_type)
            : /\.(png|jpe?g|webp|gif)$/i.test(file.filename)),
    );
    let url = attachment?.proxy_url ?? attachment?.url;
    if (!url && !attachmentId) {
        url = message?.content?.match(/\bhttps:\/\/[^\s<>]+?\.gif(?:[?#][^\s<>]*?)?(?=[.,!?)]*(?:$|[\s>]))/i)?.[0];
    }
    if (!url && !attachmentId) {
        for (const embed of message?.embeds ?? []) {
            const image = embed.image ?? embed.thumbnail;
            url = image?.proxy_url || image?.url;
            if (url) break;
        }
    }
    if (!url || !/^https:\/\//i.test(url)) return;
    children.push({
        id: "vc-gifmaker",
        label: "Make GIF",
        async onClick() {
            try {
                const response = await fetch(url);
                if (!response.ok) throw new Error("Could not download the image.");
                const frames = await decode(await response.bytes());
                const source = frames[0];
                const scale = Math.min(1, settings.store.maxWidth / source.width, settings.store.maxHeight / source.height);
                let width = Math.max(1, Math.round(source.width * scale));
                let height = Math.max(1, Math.round(source.height * scale));
                let mode = settings.store.lastCaptionMode;
                let base = Math.min(80, Math.max(0, settings.store.lastBubbleTipBase * 100));
                let tipX = 30;
                let tipY = 40;
                let captionText = settings.store.lastCaptionText;
                let size = settings.store.lastCaptionSize;
                let family = settings.store.lastFontFamily;
                let exporting = false;
                function controls(): Equicord.UiNode {
                    const options: Equicord.UiNode[] = mode === "speechbubble" ? [
                        { type: "text", text: "Base position" },
                        { type: "slider", id: "base", action: "base", value: base, markers: [0, 20, 40, 60, 80] },
                        { type: "text", text: "Tip position" },
                        { type: "slider", id: "tip-x", action: "tip-x", value: tipX, markers: [0, 25, 50, 75, 100] },
                        { type: "text", text: "Tip height" },
                        { type: "slider", id: "tip-y", action: "tip-y", value: tipY, markers: [16, 30, 50, 75, 100] },
                    ] : mode === "caption" ? [
                        { type: "input", id: "text", value: captionText, placeholder: "Enter caption...", action: "text" },
                        { type: "text", text: "Font" },
                        { type: "select", id: "font", value: family, action: "font", options: [
                            { label: "Sans serif", value: "Arial" },
                            { label: "Serif", value: "serif" },
                            { label: "Monospace", value: "monospace" },
                        ] },
                        { type: "text", text: "Font size" },
                        { type: "input", id: "size", value: String(size), action: "size" },
                    ] : [];
                    return {
                        type: "scroll",
                        maxHeight: 500,
                        gap: 8,
                        children: [
                            { type: "image", src: url, width: Math.min(320, 180 * source.width / source.height), height: Math.min(180, 320 * source.height / source.width) },
                            { type: "text", text: "Width" },
                            { type: "input", id: "width", value: String(width), action: "width" },
                            { type: "text", text: "Height" },
                            { type: "input", id: "height", value: String(height), action: "height" },
                            { type: "select", id: "mode", value: mode, action: "mode", options: [
                                { label: "None", value: "none" },
                                { label: "Caption", value: "caption" },
                                { label: "Speech bubble", value: "speechbubble" },
                            ] },
                            ...options,
                        ],
                    };
                }
                const modal = openModal({
                    title: "Make GIF",
                    body: controls(),
                    footer: [
                        { label: "Preview", action: "preview", variant: "secondary" },
                        { label: "Export", action: "export", variant: "primary" },
                    ],
                    async onAction(action, value) {
                        if (action === "width") width = Number(value);
                        if (action === "height") height = Number(value);
                        if (action === "mode") {
                            mode = value ?? "none";
                            modal.update({ body: controls() });
                        }
                        if (action === "base") base = Number(value);
                        if (action === "tip-x") tipX = Number(value);
                        if (action === "tip-y") tipY = Number(value);
                        if (action === "text") captionText = String(value);
                        if (action === "font") family = String(value);
                        if (action === "size") size = Number(value);
                        if ((action !== "export" && action !== "preview") || exporting) return;
                        const caption = mode === "caption";
                        const w = width, h = height;
                        if (![w, h].every(n => Number.isInteger(n) && n > 0 && n <= 4096))
                            return showToast?.("Enter dimensions between 1 and 4096 pixels.", "critical");
                        if (caption && captionText && (w <= 20 || !(size >= 10 && size <= 100)))
                            return showToast?.("Use a width over 20 pixels and a font size from 10 to 100.", "critical");
                        exporting = true;
                        try {
                            settings.store.lastCaptionMode = mode;
                            settings.store.lastCaptionText = captionText;
                            if (size >= 10 && size <= 100) settings.store.lastCaptionSize = size;
                            settings.store.lastFontFamily = family;
                            const strip = caption && captionText ? await text(w, captionText, {
                                font: family === "serif" || family === "monospace" ? family : "sans-serif",
                                size, padding: 10, background: 0xffffffff,
                            }) : undefined;
                            const top = strip?.height ?? 0;
                            if (h + top > 4096 || w * (h + top) * frames.length > 16777216)
                                return showToast?.("Use smaller dimensions for this animation.", "critical");
                            let bubble: Equicord.ImageFrame | undefined;
                            if (mode === "speechbubble") {
                                if (!(base >= 0 && base <= 80 && tipX >= 0 && tipX <= 100 && tipY >= 16 && tipY <= 100))
                                    return showToast?.("Choose a valid speech bubble position.", "critical");
                                settings.store.lastBubbleTipBase = base / 100;
                                const width = Math.min(w, 512), height = Math.min(h, 512);
                                const data = new Uint8Array(width * height * 4);
                                const edge = Math.max(1, Math.round(height / 160));
                                for (let y = 0; y < height * 0.15; y++) {
                                    const span = Math.sqrt(Math.max(0, 0.75 - 5 * y / height));
                                    const start = Math.max(0, Math.floor(width * (0.5 - span)));
                                    const end = width - start;
                                    data.fill(255, y * width * 4 + start * 4, (y * width + end) * 4);
                                }
                                const tip = Math.round(height * tipY / 100);
                                const start = Math.floor(height * 0.09);
                                for (let y = start; y < tip; y++) {
                                    const t = (y - start) / (tip - start);
                                    const left = Math.floor(width * (base * (1 - t) + tipX * t) / 100);
                                    const right = Math.ceil(left + width * 0.2 * (1 - t));
                                    data.fill(255, (y * width + left) * 4, (y * width + Math.min(width, right)) * 4);
                                }
                                for (let y = 0; y < height; y++) {
                                    for (let x = 0; x < width; x++) {
                                        const i = (y * width + x) * 4;
                                        if (data[i + 3] && (!data[i + 3 + width * edge * 4]
                                            || (x >= edge && !data[i + 3 - edge * 4])
                                            || (x + edge < width && !data[i + 3 + edge * 4]))) data.fill(0, i, i + 3);
                                    }
                                }
                                bubble = { width, height, data, delay: 0 };
                            }
                            const output = [];
                            for (const image of action === "preview" ? [source] : frames) {
                                if (!strip && !bubble && w === image.width && h === image.height) output.push(image);
                                else {
                                    const layers = [{ image, x: 0, y: top, width: w, height: h }];
                                    if (strip) layers.push({ image: strip, x: 0, y: 0, width: w, height: top });
                                    if (bubble) layers.push({ image: bubble, x: 0, y: 0, width: w, height: h });
                                    const frame = await canvas(w, h + top, layers);
                                    frame.delay = image.delay;
                                    output.push(frame);
                                }
                            }
                            if (action === "preview") {
                                const scale = Math.min(1, 400 / w, 360 / (h + top));
                                const width = Math.max(1, Math.round(w * scale)), height = Math.max(1, Math.round((h + top) * scale));
                                const png = await encodePng(await canvas(width, height, [{ image: output[0], x: 0, y: 0, width, height }]));
                                let binary = "";
                                for (let i = 0; i < png.length; i += 8192) binary += String.fromCharCode(...png.subarray(i, i + 8192));
                                openModal({ title: "First Frame", body: { type: "image", src: `data:image/png;base64,${btoa(binary)}`, width, height } });
                            } else if (await saveBytes("export.gif", await encodeGif(output))) modal.close();
                        } catch (error) {
                            showToast?.(String(error), "critical");
                        } finally {
                            exporting = false;
                        }
                    },
                });
            } catch (error) {
                showToast?.(String(error), "critical");
            }
        },
    });
};

migratePluginSettings("GifMaker", "gifMaker");
definePlugin({
    name: "GifMaker",
    description: "Create and caption GIFs from chat images.",
    tags: ["Emotes", "Media"],
    authors: [EquicordDevs.Leon135, EquicordDevs.benjii],
    settings,
    contextMenus: {
        message: makeGif,
        "image-context": makeGif,
    },
});
