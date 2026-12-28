import { addChatBarButton } from "@api/ChatButtons";
import { saveBytes } from "@api/Files";
import { canvas, decode, encodePng, text } from "@api/Images";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    AutoCloseModal: {
        type: OptionType.BOOLEAN,
        description: "Auto close modal when done",
        default: true,
    },
});

const characters = [
    ["airi", 0xfb8aacff, 16],
    ["akito", 0xff7722ff, 16],
    ["an", 0x00badcff, 16],
    ["emu", 0xff66bbff, 16],
    ["ena", 0xb18f6cff, 16],
    ["Haruka", 0x6495f0ff, 16],
    ["Honami", 0xf86666ff, 18],
    ["Ichika", 0x33aaeeff, 18],
    ["KAITO", 0x3366ccff, 16],
    ["Kanade", 0xbb6688ff, 17],
    ["Kohane", 0xff6699ff, 17],
    ["Len", 0xd3bd00ff, 17],
    ["Luka", 0xf88ca7ff, 16],
    ["Mafuyu", 0x7171afff, 17],
    ["Meiko", 0xe4485fff, 16],
    ["Miku", 0x33ccbbff, 16],
    ["Minori", 0xf39e7dff, 17],
    ["Mizuki", 0xca8db6ff, 17],
    ["Nene", 0x19cd94ff, 16],
    ["Rin", 0xe8a505ff, 16],
    ["Rui", 0xbb88eeff, 19],
    ["Saki", 0xf5b303ff, 18],
    ["Shiho", 0xa0c10bff, 18],
    ["Shizuku", 0x5cd0b9ff, 16],
    ["Touya", 0x0077ddff, 18],
    ["Tsukasa", 0xf09a04ff, 18],
] as const;
const poses = [1, 2, 3, 4, 6, 7, 8, 9, 11, 12, 13, 14, 16, 17, 18, 19];
let removeButton: (() => void) | undefined;
let picker: { close(): void; } | undefined;

definePlugin({
    name: "SekaiStickers",
    description: "Sekai Stickers built in discord originally from github.com/TheOriginalAyaka",
    tags: ["Chat", "Emotes"],
    authors: [Devs.MaiKokain],
    settings,

    start() {
        removeButton = addChatBarButton("sekai-stickers", {
            chat: "main",
            icon: "icons/StarShooting.svg",
            tooltip: "Sekai Stickers",
            onClick() {
                picker?.close();
                let character = 3;
                let pose = 13;
                let caption = "";
                let size = 38;
                let x = 148;
                let y = 70;
                let tilt = -2;
                let spacing = 36;
                let curve = false;
                let revision = 0;
                let timer: number | undefined;
                let image: Promise<Equicord.ImageFrame> | undefined;
                let saving = false;

                function body(preview?: string): Equicord.UiNode {
                    const options = characters.map(([name], i) => ({ label: name[0].toUpperCase() + name.slice(1), value: String(i) }));
                    const children: Equicord.UiNode[] = [
                        { type: "row", gap: 8, children: [
                            { type: "select", id: "character", action: "character", value: String(character), options },
                            { type: "select", id: "pose", action: "pose", value: String(pose), options: poses
                                .filter(p => p <= characters[character][2]).map(p => ({ label: String(p).padStart(2, "0"), value: String(p) })) },
                        ] },
                        preview ? { type: "image", src: preview, width: 296, height: 256 } : { type: "text", text: "Loading sticker..." },
                        { type: "input", id: "caption", action: "caption", multiline: true, value: caption, placeholder: "Sticker text" },
                    ];
                    for (const [id, label, value, min, max] of [
                        ["x", "Horizontal", x, 0, 296], ["y", "Vertical", y, 0, 256], ["size", "Font size", size, 10, 100],
                        ["tilt", "Rotation", tilt, -10, 10], ["spacing", "Spacing", spacing, 18, 100],
                    ] as const) {
                        children.push({ type: "text", text: label }, { type: "slider", id, action: id, value, markers: [min, max], stickToMarkers: false });
                    }
                    children.push({ type: "switch", id: "curve", action: "curve", label: "Curve text", value: curve });
                    return { type: "stack", gap: 6, children };
                }

                async function render(save: boolean) {
                    const current = revision;
                    const [folder, color] = characters[character];
                    const name = folder[0].toUpperCase() + folder.slice(1) + "_" + String(pose).padStart(2, "0");
                    try {
                        image ??= fetch(`https://st.ayaka.one/img/${folder}/${name}.png`).then(async response => {
                            if (!response.ok) throw new Error();
                            return (await decode(await response.bytes()))[0];
                        });
                        const source = await image;
                        if (current !== revision) return;
                        const scale = Math.min(296 / source.width, 256 / source.height);
                        const width = Math.round(source.width * scale);
                        const height = Math.round(source.height * scale);
                        const layers = [{ image: source, x: Math.round((296 - width) / 2), y: Math.round((256 - height) / 2), width, height }];
                        const lines = caption.split("\n").slice(0, 8);
                        const cos = Math.cos(tilt / 10), sin = Math.sin(tilt / 10);
                        const ink = new Uint8Array(296 * 256 * 4);
                        const outline = new Uint8Array(ink.length);
                        for (const [i, line] of lines.entries()) {
                            if (!line.trim()) continue;
                            const label = await text(296, line, { size, color });
                            if (current !== revision) return;
                            for (let row = 0; row < 256; row++) {
                                for (let col = 0; col < 296; col++) {
                                    const dx = col - x, dy = row - y;
                                    const u = Math.round(dx * cos + dy * sin);
                                    const v = Math.round(dy * cos - dx * sin - (curve ? u * u / (7 * size) : 0) + size - i * spacing);
                                    if (u < -148 || u >= 148 || v < 0 || v >= label.height) continue;
                                    const offset = (v * 296 + u + 148) * 4;
                                    if (!label.data[offset + 3]) continue;
                                    ink.set(label.data.subarray(offset, offset + 4), (row * 296 + col) * 4);
                                    for (let r = Math.max(0, row - 2); r <= Math.min(255, row + 2); r++) {
                                        outline.fill(255, (r * 296 + Math.max(0, col - 2)) * 4, (r * 296 + Math.min(296, col + 3)) * 4);
                                    }
                                }
                            }
                        }
                        if (caption.trim()) {
                            for (const data of [outline, ink]) {
                                layers.push({ image: { data, width: 296, height: 256, delay: 0 }, x: 0, y: 0, width: 296, height: 256 });
                            }
                        }
                        const png = await encodePng(await canvas(296, 256, layers));
                        if (current !== revision) return;
                        if (save) {
                            if (await saveBytes(name + ".png", png) && settings.store.AutoCloseModal && picker === modal) modal.close();
                            return;
                        }
                        let binary = "";
                        for (let i = 0; i < png.length; i += 8192) binary += String.fromCharCode(...png.subarray(i, i + 8192));
                        modal.update({ body: body("data:image/png;base64," + btoa(binary)) });
                    } catch {
                        if (current !== revision) return;
                        image = undefined;
                        showToast?.("Could not load or save this sticker.", "danger");
                    } finally {
                        if (save) saving = false;
                    }
                }

                const modal = openModal({
                    title: "Sekai Stickers",
                    body: body(),
                    footer: [{ id: "save", action: "save", label: "Save PNG", variant: "primary" }],
                    onClose() {
                        revision++;
                        clearTimeout(timer);
                        if (picker === modal) picker = undefined;
                    },
                    onAction(action, value) {
                        if (action === "save") {
                            if (saving) return;
                            saving = true;
                            return render(true);
                        }
                        const n = Math.round(Number(value));
                        if (action === "character" || action === "pose") {
                            if (action === "character" && characters[n]) character = n;
                            if (action === "pose" && poses.includes(n)) pose = n;
                            if (pose > characters[character][2]) pose = 1;
                            const airi = characters[character][0] === "airi";
                            const emu = characters[character][0] === "emu" && pose === 13;
                            x = airi && pose === 3 ? 140 : 148;
                            y = airi && pose === 3 ? 79 : emu ? 70 : 58;
                            size = airi && pose === 2 ? 28 : emu ? 38 : 47;
                            tilt = airi && pose === 2 ? 0 : airi && pose === 3 ? 2 : -2;
                            image = undefined;
                            modal.update({ body: body() });
                        } else if (action === "caption") caption = (value ?? "").slice(0, 256);
                        else if (action === "curve") curve = !curve;
                        else if (action === "size") size = n;
                        else if (action === "spacing") spacing = n;
                        else if (action === "x") x = n;
                        else if (action === "y") y = n;
                        else if (action === "tilt") tilt = n;
                        revision++;
                        clearTimeout(timer);
                        timer = setTimeout(() => void render(false), 120);
                    },
                });
                picker = modal;
                void render(false);
            },
        });
    },

    stop() {
        picker?.close();
        removeButton?.();
    },
});
