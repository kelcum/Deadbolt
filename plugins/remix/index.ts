import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, styles, native } = equicord;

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

function openRemixPrompt(found: MediaTarget): void {
    loadMedia(found);
    native.copyToClipboard?.(found.url);
    ui.modals.confirm({
        title: `Remix — ${found.name}`,
        body: `Loaded ${found.width}×${found.height} into Remix (URL copied to clipboard).\n${found.url}`,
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
});
