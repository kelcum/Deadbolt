import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, RestAPI, styles, native } = equicord;

const STYLE_ID = "remix-revived";
const STYLE_CSS = `.vc-remix-toolbar {
    display: flex;
    flex-direction: column;
    align-items: center;
    width: 100%;
}
.vc-remix-tools,
.vc-remix-misc,
.vc-remix-settings {
    display: flex;
    flex-direction: row;
    align-items: center;
    justify-content: center;
    margin-bottom: 5px;
    width: 100%;
    background-color: var(--modal-footer-background);
    padding: 10px 0;
    border-radius: 8px;
}
.vc-remix-editor {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 10px 0;
}`;

const VALID_MEDIA_TYPES = new Set(["image/png", "image/jpeg", "image/jpg", "image/webp", "image/gif", "image/avif"]);
const cleanups: Array<() => void> = [];

type RemixShape = "rectangle" | "ellipse" | "line" | "arrow";

interface MediaTarget {
    url: string;
    name: string;
    width: number;
    height: number;
}

type DrawOp =
    | { kind: "brush"; points: Array<[number, number]>; color: string; size: number; }
    | { kind: "shape"; shape: RemixShape; x1: number; y1: number; x2: number; y2: number; color: string; size: number; fill: boolean; };

interface RemixSession {
    media: MediaTarget | null;
    color: string;
    size: number;
    fill: boolean;
    shape: RemixShape;
    bounds: { left: number; top: number; right: number; bottom: number; };
    ops: DrawOp[];
}

function createEmptySession(): RemixSession {
    return {
        media: null,
        color: "#ff0000",
        size: 20,
        fill: false,
        shape: "rectangle",
        bounds: { left: 0, top: 0, right: -1, bottom: -1 },
        ops: [],
    };
}

let session: RemixSession = createEmptySession();

function resetBounds(): void {
    if (!session.media) {
        session.bounds = { left: 0, top: 0, right: -1, bottom: -1 };
        return;
    }
    session.bounds = { left: 0, top: 0, right: session.media.width, bottom: session.media.height };
}

function loadMedia(media: MediaTarget): void {
    session.media = media;
    session.ops = [];
    resetBounds();
}

function findMediaInMessage(msg: Record<string, any> | undefined): MediaTarget | null {
    if (!msg) return null;
    if (Array.isArray(msg.attachments)) {
        const img = msg.attachments.find((a: any) => {
            const ct = String(a?.content_type ?? "").toLowerCase().split(";")[0].trim();
            return VALID_MEDIA_TYPES.has(ct) || /\.(?:png|jpe?g|gif|webp|avif)(?:\?|$)/i.test(String(a?.url ?? ""));
        });
        if (img?.url) {
            return {
                url: String(img.url),
                name: String(img.filename || "attachment"),
                width: Number(img.width) > 0 ? Number(img.width) : 800,
                height: Number(img.height) > 0 ? Number(img.height) : 600,
            };
        }
    }
    if (Array.isArray(msg.embeds)) {
        for (const emb of msg.embeds) {
            const src = emb?.image ?? emb?.thumbnail;
            if (src?.url) {
                return {
                    url: String(src.url),
                    name: String(emb.title || "embed"),
                    width: Number(src.width) > 0 ? Number(src.width) : 800,
                    height: Number(src.height) > 0 ? Number(src.height) : 600,
                };
            }
        }
    }
    if (typeof msg.content === "string") {
        const urlMatch = msg.content.match(/https?:\/\/\S+\.(?:png|jpe?g|gif|webp|avif)(?:\?\S*)?/i);
        if (urlMatch) {
            return { url: urlMatch[0], name: "image", width: 800, height: 600 };
        }
    }
    return null;
}

function escapeXml(str: string): string {
    return str.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function renderSessionSvg(): string | null {
    if (!session.media) return null;
    const { url, width, height } = session.media;
    const left = Math.max(0, Math.min(session.bounds.left, width));
    const top = Math.max(0, Math.min(session.bounds.top, height));
    const right = session.bounds.right > left ? Math.min(session.bounds.right, width) : width;
    const bottom = session.bounds.bottom > top ? Math.min(session.bounds.bottom, height) : height;
    const vw = Math.max(1, right - left);
    const vh = Math.max(1, bottom - top);

    const layerParts: string[] = [];
    for (const op of session.ops) {
        if (op.kind === "brush") {
            const pts = op.points.map(([x, y]) => `${x},${y}`).join(" ");
            layerParts.push(
                `<polyline fill="none" stroke="${escapeXml(op.color)}" stroke-width="${op.size}" stroke-linecap="round" stroke-linejoin="round" points="${pts}"/>`,
            );
        } else {
            const fillAttr = op.fill ? escapeXml(op.color) : "none";
            if (op.shape === "rectangle") {
                const x = Math.min(op.x1, op.x2);
                const y = Math.min(op.y1, op.y2);
                const w = Math.abs(op.x2 - op.x1);
                const h = Math.abs(op.y2 - op.y1);
                layerParts.push(`<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${fillAttr}" stroke="${escapeXml(op.color)}" stroke-width="${op.size}"/>`);
            } else if (op.shape === "ellipse") {
                const cx = (op.x1 + op.x2) / 2;
                const cy = (op.y1 + op.y2) / 2;
                const rx = Math.abs(op.x2 - op.x1) / 2;
                const ry = Math.abs(op.y2 - op.y1) / 2;
                layerParts.push(`<ellipse cx="${cx}" cy="${cy}" rx="${rx}" ry="${ry}" fill="${fillAttr}" stroke="${escapeXml(op.color)}" stroke-width="${op.size}"/>`);
            } else if (op.shape === "line") {
                layerParts.push(`<line x1="${op.x1}" y1="${op.y1}" x2="${op.x2}" y2="${op.y2}" stroke="${escapeXml(op.color)}" stroke-width="${op.size}"/>`);
            } else if (op.shape === "arrow") {
                const angle = Math.atan2(op.y2 - op.y1, op.x2 - op.x1);
                const head = Math.max(10, op.size * 1.5);
                const ax = op.x2 - head * Math.cos(angle - Math.PI / 6);
                const ay = op.y2 - head * Math.sin(angle - Math.PI / 6);
                const bx = op.x2 - head * Math.cos(angle + Math.PI / 6);
                const by = op.y2 - head * Math.sin(angle + Math.PI / 6);
                layerParts.push(
                    `<line x1="${op.x1}" y1="${op.y1}" x2="${op.x2}" y2="${op.y2}" stroke="${escapeXml(op.color)}" stroke-width="${op.size}"/>`
                    + `<polygon points="${op.x2},${op.y2} ${ax.toFixed(1)},${ay.toFixed(1)} ${bx.toFixed(1)},${by.toFixed(1)}" fill="${fillAttr}" stroke="${escapeXml(op.color)}" stroke-width="${op.size}"/>`,
                );
            }
        }
    }

    return `<svg xmlns="http://www.w3.org/2000/svg" width="${vw}" height="${vh}" viewBox="${left} ${top} ${vw} ${vh}"><image href="${escapeXml(url)}" x="0" y="0" width="${width}" height="${height}"/>${layerParts.join("")}</svg>`;
}

function openRemixPrompt(found: MediaTarget): void {
    loadMedia(found);
    native.copyToClipboard?.(found.url);
    ui.modals.confirm({
        title: `Remix — ${found.name}`,
        body: `Loaded ${found.width}×${found.height} into Remix (URL copied to clipboard).\nUse /remix crop|shape|brush|export or open externally:\n${found.url}`,
        confirmText: "Open Media",
        onConfirm() {
            native.openExternal?.(found.url);
            native.showToast?.("Opened media externally for remixing.", "success");
        },
    });
}

definePlugin({
    name: "RemixRevived",
    description: "Revives Remix and brings it to Desktop",
    tags: ["Customisation", "Fun"],
    authors: [
        { name: "MrDiamond", id: "523338295644782592" },
        { name: "meowabyte", id: "105170831130234880" },
    ],

    start() {
        cleanups.push(
            styles.register(STYLE_ID, STYLE_CSS),
            ui.contextMenus.add("channel-attach", {
                icon: "icons/Remix.svg",
                id: "vc-remix",
                label: "Remix",
                onClick(event) {
                    const clip = String(native.readClipboard?.() ?? "").trim();
                    let found: MediaTarget | null = /^https?:\/\/\S+$/i.test(clip)
                        ? { url: clip, name: "clipboard image", width: 800, height: 600 }
                        : null;
                    if (!found && event.channelId) {
                        const recent = [...stores.messages(event.channelId, 20)].reverse();
                        for (const m of recent) {
                            const media = findMediaInMessage(m);
                            if (media) {
                                found = media;
                                break;
                            }
                        }
                    }
                    if (!found) {
                        native.showToast?.("Remix: copy an image URL or select a message with an image first.", "warning");
                        return;
                    }
                    openRemixPrompt(found);
                },
            }),
            ui.contextMenus.add("message", {
                icon: "icons/Remix.svg",
                id: "vc-remix",
                label: "Remix",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const found = findMediaInMessage(msg);
                    if (!found) {
                        native.showToast?.("Remix: no image or media attachment found on this message.", "warning");
                        return;
                    }
                    openRemixPrompt(found);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        session = createEmptySession();
    },

    commands: [
        {
            name: "remix",
            description: "Load, crop, draw shapes/brush strokes, clear, or export a remixed image",
            usage: "/remix <load [id|url]|crop <l t r b|reset>|shape <rect|ellipse|line|arrow> <x1 y1 x2 y2>|brush <x,y ...>|style [color] [size] [fill]|clear|export|send>",
            execute(ctx) {
                const sub = (ctx.args[0] || "status").toLowerCase();
                if (sub === "load") {
                    const target = (ctx.args[1] || "").trim();
                    let found: MediaTarget | null = null;
                    if (/^https?:\/\//i.test(target)) {
                        found = { url: target, name: "image", width: 800, height: 600 };
                    } else if (target) {
                        found = findMediaInMessage(stores.message(ctx.channelId, target));
                    } else {
                        const recent = [...stores.messages(ctx.channelId, 20)].reverse();
                        for (const m of recent) {
                            found = findMediaInMessage(m);
                            if (found) break;
                        }
                    }
                    if (!found) {
                        messages.sendBotMessage(ctx.channelId, "Remix: no image found to load.");
                        return { cancel: true };
                    }
                    loadMedia(found);
                    messages.sendBotMessage(ctx.channelId, `Remix: loaded "${found.name}" (${found.width}×${found.height}).`);
                } else if (sub === "crop") {
                    if (!session.media) {
                        messages.sendBotMessage(ctx.channelId, "Remix: load an image first with /remix load.");
                        return { cancel: true };
                    }
                    if ((ctx.args[1] || "").toLowerCase() === "reset") {
                        resetBounds();
                        messages.sendBotMessage(ctx.channelId, `Remix: reset crop bounds to 0,0..${session.bounds.right},${session.bounds.bottom}.`);
                    } else {
                        const nums = ctx.args.slice(1, 5).map(Number);
                        if (nums.length < 4 || nums.some(n => !Number.isFinite(n))) {
                            messages.sendBotMessage(ctx.channelId, "Usage: /remix crop <left> <top> <right> <bottom> | reset");
                            return { cancel: true };
                        }
                        const [l, t, r, b] = nums;
                        session.bounds = { left: Math.min(l, r), top: Math.min(t, b), right: Math.max(l, r), bottom: Math.max(t, b) };
                        messages.sendBotMessage(ctx.channelId, `Remix: crop set to ${session.bounds.left},${session.bounds.top}..${session.bounds.right},${session.bounds.bottom}.`);
                    }
                } else if (sub === "style") {
                    for (const token of ctx.args.slice(1)) {
                        if (/^#[0-9a-f]{3,8}$/i.test(token)) session.color = token;
                        else if (token === "fill" || token === "true") session.fill = true;
                        else if (token === "nofill" || token === "false") session.fill = false;
                        else if (/^\d+$/.test(token)) session.size = Math.max(1, Math.min(500, Number(token)));
                    }
                    messages.sendBotMessage(ctx.channelId, `Remix style: color=${session.color}, size=${session.size}, fill=${session.fill}.`);
                } else if (sub === "shape") {
                    if (!session.media) {
                        messages.sendBotMessage(ctx.channelId, "Remix: load an image first with /remix load.");
                        return { cancel: true };
                    }
                    const rawKind = (ctx.args[1] || "").toLowerCase();
                    const shape: RemixShape = rawKind === "rect" || rawKind === "rectangle"
                        ? "rectangle"
                        : rawKind === "ellipse"
                            ? "ellipse"
                            : rawKind === "line"
                                ? "line"
                                : rawKind === "arrow"
                                    ? "arrow"
                                    : "rectangle";
                    const coords = ctx.args.slice(2, 6).map(Number);
                    if (coords.length < 4 || coords.some(n => !Number.isFinite(n))) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /remix shape <rectangle|ellipse|line|arrow> <x1> <y1> <x2> <y2>");
                        return { cancel: true };
                    }
                    session.shape = shape;
                    session.ops.push({
                        kind: "shape",
                        shape,
                        x1: coords[0],
                        y1: coords[1],
                        x2: coords[2],
                        y2: coords[3],
                        color: session.color,
                        size: session.size,
                        fill: session.fill,
                    });
                    messages.sendBotMessage(ctx.channelId, `Remix: added ${shape} (${session.ops.length} op(s) total).`);
                } else if (sub === "brush") {
                    if (!session.media) {
                        messages.sendBotMessage(ctx.channelId, "Remix: load an image first with /remix load.");
                        return { cancel: true };
                    }
                    const points: Array<[number, number]> = [];
                    for (const token of ctx.args.slice(1)) {
                        const [xs, ys] = token.split(",");
                        const x = Number(xs);
                        const y = Number(ys);
                        if (Number.isFinite(x) && Number.isFinite(y)) points.push([x, y]);
                    }
                    if (points.length < 2) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /remix brush x1,y1 x2,y2 ...");
                        return { cancel: true };
                    }
                    session.ops.push({ kind: "brush", points, color: session.color, size: session.size });
                    messages.sendBotMessage(ctx.channelId, `Remix: added brush stroke (${points.length} pts).`);
                } else if (sub === "clear") {
                    session.ops = [];
                    resetBounds();
                    messages.sendBotMessage(ctx.channelId, "Remix: cleared drawings and reset crop bounds.");
                } else if (sub === "export") {
                    const svg = renderSessionSvg();
                    if (!svg) {
                        messages.sendBotMessage(ctx.channelId, "Remix: no image loaded.");
                        return { cancel: true };
                    }
                    native.copyToClipboard?.(svg);
                    messages.sendBotMessage(ctx.channelId, `Remix: copied composed SVG (${svg.length} bytes, ${session.ops.length} op(s)) to clipboard.`);
                } else if (sub === "send") {
                    if (!session.media) {
                        messages.sendBotMessage(ctx.channelId, "Remix: no image loaded.");
                        return { cancel: true };
                    }
                    void RestAPI.post({
                        url: `/channels/${ctx.channelId}/messages`,
                        body: { content: session.media.url },
                    }).catch(() => messages.sendBotMessage(ctx.channelId, "Remix: failed to send image."));
                } else {
                    messages.sendBotMessage(
                        ctx.channelId,
                        session.media
                            ? `Remix active: "${session.media.name}" (${session.media.width}×${session.media.height}), ops=${session.ops.length}, color=${session.color}, size=${session.size}.`
                            : "Remix: no active image. Use right-click -> Remix or /remix load [url|messageId].",
                    );
                }
                return { cancel: true };
            },
        },
    ],
});
