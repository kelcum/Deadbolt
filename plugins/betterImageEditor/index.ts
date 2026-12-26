import * as DataStore from "@api/DataStore";
import { pickFiles, pickJson, saveBytes, saveJson } from "@api/Files";
import { canvas, decode, encodeGif, encodePng } from "@api/Images";
import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

type Kind = string;
type Group = "original" | "cropped";

interface CropState {
    zoomRatio: number;
    imageRotation: number;
    offsetRatio: { x: number; y: number; };
}

interface Entry {
    id: string;
    name: string;
    type?: string;
    kind: Kind;
    group: Group;
    sig: string;
    added: number;
    crop?: CropState;
    pinned?: boolean;
    used?: number;
    from?: string;
}

const INDEX = "index";
const FILENAME = "better-image-editor.json";
const libraryStore = DataStore.createStore("BetterImageEditor", "library");

const fileKey = (id: string) => `file:${id}`;
const thumbKey = (id: string) => `thumb:${id}`;
const historyKey = (kind: Kind) => `history:${kind}`;
const isDataUrl = (value: unknown): value is string => typeof value === "string" && value.startsWith("data:");
const isSig = (value: unknown): value is string => typeof value === "string" && /^\d+:[0-9a-f]{64}$/.test(value);

const EXTENSIONS: Record<string, string> = {
    "image/gif": "gif",
    "image/png": "png",
    "image/jpeg": "jpg",
    "image/webp": "webp",
};

const KIND_NAMES: Record<string, string> = {
    AVATAR: "avatars",
    BANNER: "banners",
    GUILD_ICON: "server icons",
    GUILD_BANNER: "server banners",
    SCHEDULED_EVENT_IMAGE: "event covers",
    HOME_HEADER: "home headers",
    AVATAR_DECORATION: "decorations",
    PERSONAL_WIDGET_COVER: "widget covers",
    PERSONAL_WIDGET_FIELD: "widget images",
};

const kindName = (kind: Kind) => KIND_NAMES[kind] ?? kind.toLowerCase().replace(/_/g, " ");

let turn: Promise<unknown> = Promise.resolve();

function queued<T>(work: () => Promise<T>): Promise<T> {
    const result = turn.then(work);
    turn = result.catch(() => { });
    return result;
}

function pluralise(count: number, word: string): string {
    return `${count} ${count === 1 ? word : `${word}s`}`;
}

function makeId(): string {
    return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

// Pure-JS SHA-256 (Boa-safe) so signatures match upstream's `<size>:<sha256hex>` format.
const SHA256_K = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

function sha256Hex(bytes: Uint8Array): string {
    const bitLen = bytes.length * 8;
    const paddedLen = Math.ceil((bytes.length + 9) / 64) * 64;
    const buf = new Uint8Array(paddedLen);
    buf.set(bytes);
    buf[bytes.length] = 0x80;
    const view = new DataView(buf.buffer);
    view.setUint32(paddedLen - 8, Math.floor(bitLen / 0x100000000), false);
    view.setUint32(paddedLen - 4, bitLen >>> 0, false);

    let h0 = 0x6a09e667, h1 = 0xbb67ae85, h2 = 0x3c6ef372, h3 = 0xa54ff53a;
    let h4 = 0x510e527f, h5 = 0x9b05688c, h6 = 0x1f83d9ab, h7 = 0x5be0cd19;
    const w = new Uint32Array(64);

    for (let off = 0; off < paddedLen; off += 64) {
        for (let i = 0; i < 16; i++) w[i] = view.getUint32(off + i * 4, false);
        for (let i = 16; i < 64; i++) {
            const s0 = ((w[i - 15] >>> 7) | (w[i - 15] << 25)) ^ ((w[i - 15] >>> 18) | (w[i - 15] << 14)) ^ (w[i - 15] >>> 3);
            const s1 = ((w[i - 2] >>> 17) | (w[i - 2] << 15)) ^ ((w[i - 2] >>> 19) | (w[i - 2] << 13)) ^ (w[i - 2] >>> 10);
            w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
        }
        let a = h0, b = h1, c = h2, d = h3, e = h4, f = h5, g = h6, h = h7;
        for (let i = 0; i < 64; i++) {
            const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
            const ch = (e & f) ^ (~e & g);
            const t1 = (h + S1 + ch + SHA256_K[i] + w[i]) >>> 0;
            const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
            const maj = (a & b) ^ (a & c) ^ (b & c);
            const t2 = (S0 + maj) >>> 0;
            h = g; g = f; f = e; e = (d + t1) >>> 0;
            d = c; c = b; b = a; a = (t1 + t2) >>> 0;
        }
        h0 = (h0 + a) >>> 0; h1 = (h1 + b) >>> 0; h2 = (h2 + c) >>> 0; h3 = (h3 + d) >>> 0;
        h4 = (h4 + e) >>> 0; h5 = (h5 + f) >>> 0; h6 = (h6 + g) >>> 0; h7 = (h7 + h) >>> 0;
    }

    return [h0, h1, h2, h3, h4, h5, h6, h7].map(n => n.toString(16).padStart(8, "0")).join("");
}

function decodeDataUrlInfo(dataUrl: string): { mime: string; bytes: Uint8Array; } | null {
    const m = dataUrl.match(/^data:([^;,]+)?(?:;charset=[^;,]+)?(;base64)?,(.*)$/s);
    if (!m) return null;
    const mime = (m[1] || "image/png").toLowerCase();
    const isBase64 = Boolean(m[2]);
    const raw = m[3];
    if (isBase64) {
        try {
            const bin = atob(raw);
            const out = new Uint8Array(bin.length);
            for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
            return { mime, bytes: out };
        } catch {
            return null;
        }
    }
    try {
        return { mime, bytes: new TextEncoder().encode(decodeURIComponent(raw)) };
    } catch {
        return null;
    }
}

function signatureForDataUrl(dataUrl: string): { mime: string; sig: string; } | null {
    const info = decodeDataUrlInfo(dataUrl);
    if (!info) return null;
    return { mime: info.mime, sig: `${info.bytes.length}:${sha256Hex(info.bytes)}` };
}

function byRecency(entries: Entry[]): Entry[] {
    return [...entries].sort((a, b) => (b.used ?? b.added) - (a.used ?? a.added));
}

function trim(entries: Entry[], limit: number): { kept: Entry[]; dropped: Entry[]; } {
    const counts = new Map<string, number>();
    const kept: Entry[] = [];
    const dropped: Entry[] = [];

    for (const entry of byRecency(entries)) {
        if (entry.pinned) {
            kept.push(entry);
            continue;
        }
        const shelf = `${entry.kind}:${entry.group}`;
        const nth = (counts.get(shelf) ?? 0) + 1;
        counts.set(shelf, nth);
        (nth <= limit ? kept : dropped).push(entry);
    }
    return { kept, dropped };
}

async function readIndex(): Promise<Entry[]> {
    const entries = await libraryStore.get<Entry[]>(INDEX);
    return Array.isArray(entries) ? entries : [];
}

async function writeIndex(entries: Entry[]): Promise<void> {
    await libraryStore.set(INDEX, entries);
}

async function forgetBlobs(ids: string[]): Promise<void> {
    if (!ids.length) return;
    await libraryStore.delMany(ids.flatMap(id => [fileKey(id), thumbKey(id)]));
}

function recordApplied(kind: Kind, id: string | null): Promise<void> {
    return queued(async () => {
        const worn = (await libraryStore.get<(string | null)[]>(historyKey(kind))) ?? [];
        if (worn[0] === id) return;
        const next = [id, ...worn.filter(seen => seen !== id)].slice(0, 5);
        await libraryStore.set(historyKey(kind), next);
    });
}

function addDataUrl(dataUrl: string, kind: Kind, group: Group, limit: number, nameHint?: string): Promise<Entry | null> {
    return queued(async () => {
        const sigInfo = signatureForDataUrl(dataUrl);
        if (!sigInfo) return null;
        const { mime, sig } = sigInfo;
        const stored = await readIndex();
        const sameShelf = (entry: Entry) => entry.kind === kind && entry.group === group;

        const known = stored.find(entry => sameShelf(entry) && entry.sig === sig);
        if (known) {
            known.used = Date.now();
            await writeIndex(byRecency(stored));
            return known;
        }

        const id = makeId();
        const ext = EXTENSIONS[mime] ?? "png";
        const name = nameHint || `${kind.toLowerCase()}-${new Date().toISOString().slice(0, 10)}.${ext}`;
        await libraryStore.setMany([[fileKey(id), dataUrl], [thumbKey(id), dataUrl]]);

        const entry: Entry = { id, name, type: mime, kind, group, sig, added: Date.now() };
        const { kept, dropped } = trim([entry, ...stored], limit);
        await writeIndex(kept);
        await forgetBlobs(dropped.map(other => other.id));
        return entry;
    });
}

function clearLibraryStore(): Promise<void> {
    return queued(async () => {
        await libraryStore.clear();
    });
}

function forgetCrops(): Promise<number> {
    return queued(async () => {
        const entries = await readIndex();
        const framed = entries.filter(entry => entry.crop);
        for (const entry of framed) delete entry.crop;
        await writeIndex(entries);
        return framed.length;
    });
}

async function exportAll(): Promise<string> {
    const entries = await readIndex();
    const pictures: Array<Entry & { file: string; thumb: string; }> = [];
    for (const entry of entries) {
        const [file, thumb] = await Promise.all([
            libraryStore.get<string>(fileKey(entry.id)),
            libraryStore.get<string>(thumbKey(entry.id)),
        ]);
        if (!isDataUrl(file) || !isDataUrl(thumb)) continue;
        pictures.push({ ...entry, file, thumb });
    }
    return JSON.stringify({ format: "BetterImageEditor", version: 2, pictures }, null, 4);
}

function importAll(json: string, limit: number): Promise<number> {
    const parsed = JSON.parse(json);
    if (parsed?.format !== "BetterImageEditor" || !Array.isArray(parsed.pictures)) {
        throw new Error("that file is not a picture library");
    }

    const sigById = new Map<string, string>(
        parsed.pictures
            .filter((p: any) => p && typeof p.id === "string" && typeof p.sig === "string")
            .map((p: Entry) => [p.id, p.sig]),
    );

    return queued(async () => {
        const entries = await readIndex();
        const known = new Set(entries.map(e => `${e.kind}:${e.group}:${e.sig}`));
        const imported: Entry[] = [];

        try {
            for (const raw of parsed.pictures) {
                if (!raw || typeof raw !== "object") continue;
                const { file, thumb, ...picture } = raw as Record<string, any>;
                if (
                    typeof picture.name !== "string"
                    || typeof picture.kind !== "string"
                    || typeof picture.sig !== "string"
                    || typeof picture.added !== "number"
                    || (picture.group !== "original" && picture.group !== "cropped")
                    || !isDataUrl(file)
                    || !isDataUrl(thumb)
                ) {
                    continue;
                }
                const shelfKey = `${picture.kind}:${picture.group}:${picture.sig}`;
                if (known.has(shelfKey)) continue;

                const id = makeId();
                known.add(shelfKey);
                await libraryStore.setMany([[fileKey(id), file], [thumbKey(id), thumb]]);
                imported.push({
                    id,
                    name: picture.name,
                    type: typeof picture.type === "string" ? picture.type : undefined,
                    kind: picture.kind,
                    group: picture.group,
                    sig: picture.sig,
                    added: picture.added,
                    crop: picture.crop && typeof picture.crop === "object" ? picture.crop : undefined,
                    pinned: typeof picture.pinned === "boolean" ? picture.pinned : undefined,
                    used: typeof picture.used === "number" ? picture.used : undefined,
                    from: isSig(picture.from) ? picture.from : sigById.get(picture.from),
                });
            }
        } catch (err) {
            await forgetBlobs(imported.map(e => e.id));
            throw err;
        }

        const { kept, dropped } = trim([...entries, ...imported], limit);
        await writeIndex(kept);
        await forgetBlobs(dropped.map(e => e.id));
        return kept.filter(entry => imported.includes(entry)).length;
    });
}

async function exportLibrary(): Promise<void> {
    try {
        await saveJson(FILENAME, await exportAll());
    } catch (err) {
        console.error("[BetterImageEditor] could not export the library", err);
        showToast?.("Could not export your pictures", "critical");
    }
}

async function importLibrary(): Promise<void> {
    try {
        const json = await pickJson();
        if (!json) return;
        const added = await importAll(json, settings.store.librarySize);
        showToast?.(
            added ? `Added ${pluralise(added, "picture")}` : "Nothing new in that file",
            "success",
        );
    } catch (err) {
        console.error("[BetterImageEditor] could not import the library", err);
        showToast?.("Could not read that file", "critical");
    }
}

function handleCapturedImage(dataUrl: string, kind: Kind, trackApplied: boolean): void {
    if (!settings.store.saveCropped) return;
    const run = () => {
        void addDataUrl(dataUrl, kind, "cropped", settings.store.librarySize)
            .then(entry => {
                if (entry && trackApplied) {
                    return recordApplied(kind, entry.id);
                }
            })
            .catch(err => console.error("[BetterImageEditor] could not keep the cropped copy", err));
    };

    if (!settings.store.askBeforeSavingCropped) {
        run();
        return;
    }

    confirmAction({
        title: "Keep the cropped copy?",
        body: `It goes on the cropped ${kindName(kind)} shelf, next to your originals.`,
        confirmText: "Keep",
        onConfirm: run,
    });
}

function dataUrl(bytes: Uint8Array, mime: string) {
    let binary = "";
    for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
    return `data:${mime};base64,${btoa(binary)}`;
}

async function openShelf(kind: Kind) {
    let entries = (await readIndex()).filter(entry => entry.kind === kind);
    let entry: Entry | undefined;
    let frames: Equicord.ImageFrame[] = [];
    let zoom = 100, x = 0, y = 0;
    let rotation: 0 | 90 | 180 | 270 = 0;
    let revision = 0;
    let saving = false;
    let previewTimer: number | undefined;
    const ratio = kind.includes("BANNER") ? 2.5 : 1;

    function shelf(): Equicord.UiNode {
        return {
            type: "stack", gap: 6,
            children: [
                { type: "button", id: "pick", action: "pick", label: "Add Original" },
                ...entries.map(({ name, id, group }): Equicord.UiNode => ({
                    type: "button", id, action: "edit:" + id, label: name + (group === "original" ? " (Original)" : " (Cropped)"),
                })),
            ],
        };
    }

    function crop(image: Equicord.ImageFrame, width: number) {
        const height = Math.round(width / ratio);
        const sideways = rotation === 90 || rotation === 270;
        const w = sideways ? image.height : image.width;
        const h = sideways ? image.width : image.height;
        const scale = Math.max(width / w, height / h) * zoom / 100;
        const scaledWidth = Math.ceil(w * scale);
        const scaledHeight = Math.ceil(h * scale);
        return canvas(width, height, [{
            image, width: scaledWidth, height: scaledHeight, rotate: rotation,
            x: Math.round((width - scaledWidth) * (x + 100) / 200),
            y: Math.round((height - scaledHeight) * (y + 100) / 200),
        }]);
    }

    async function preview() {
        const ticket = ++revision;
        const png = await encodePng(await crop(frames[0], 256));
        if (ticket !== revision) return;
        const children: Equicord.UiNode[] = [{
            type: "image", src: dataUrl(png, "image/png"), width: 256, height: Math.round(256 / ratio),
        }];
        for (const [id, label, value, markers] of [
            ["zoom", "Zoom", zoom, [100, 150, 200, 300, 400]],
            ["x", "Horizontal", x, [-100, 0, 100]],
            ["y", "Vertical", y, [-100, 0, 100]],
        ] as const) {
            children.push({ type: "text", text: label }, { type: "slider", id, action: id, value, markers, stickToMarkers: false });
        }
        modal.update({
            body: { type: "stack", gap: 6, children },
            footer: [{ label: "Back", action: "back" }, { label: "Rotate", action: "rotate" }, { label: "Save As", action: "save" }],
        });
    }

    const modal = openModal({
        title: "Saved " + kindName(kind),
        body: shelf(),
        onClose() {
            clearTimeout(previewTimer);
            revision++;
        },
        async onAction(action, value) {
            if (saving) return;
            clearTimeout(previewTimer);
            try {
                if (action === "back") {
                    revision++;
                    frames = [];
                    entry = undefined;
                    entries = (await readIndex()).filter(item => item.kind === kind);
                    modal.update({ body: shelf(), footer: [] });
                    return;
                }
                if (action === "pick" || action.startsWith("edit:")) {
                    const ticket = ++revision;
                    let selected = entries.find(item => item.id === action.slice(5));
                    let bytes: Uint8Array | undefined;
                    let name = "", mime = "";
                    if (action === "pick") {
                        const file = (await pickFiles({ accept: ".png,.jpg,.jpeg,.gif,.webp" }))?.[0];
                        if (!file || ticket !== revision) return;
                        name = file.name;
                        const extension = name.toLowerCase().split(".").pop()?.replace("jpeg", "jpg");
                        mime = Object.keys(EXTENSIONS).find(type => EXTENSIONS[type] === extension) ?? "";
                        if (!mime) return;
                        bytes = file.bytes;
                    } else if (selected) {
                        const original = await libraryStore.get<string>(fileKey(selected.id));
                        if (isDataUrl(original)) bytes = decodeDataUrlInfo(original)?.bytes;
                    }
                    if (!bytes || ticket !== revision) return;
                    const decoded = await decode(bytes);
                    if (!decoded.length || ticket !== revision) return;
                    if (mime) selected = await addDataUrl(dataUrl(bytes, mime), kind, "original", settings.store.librarySize, name) ?? undefined;
                    if (!selected || ticket !== revision) return;
                    entry = selected;
                    frames = decoded;
                    const saved = settings.store.rememberCrop ? entry.crop : undefined;
                    zoom = Math.max(100, Math.min(400, Number(saved?.zoomRatio) * 100 || 100));
                    x = Math.max(-100, Math.min(100, Number(saved?.offsetRatio?.x) * 100 || 0));
                    y = Math.max(-100, Math.min(100, Number(saved?.offsetRatio?.y) * 100 || 0));
                    rotation = ([90, 180, 270] as const).find(n => n === saved?.imageRotation) ?? 0;
                } else if (!entry) return;
                else if (action === "zoom") zoom = Number(value);
                else if (action === "x") x = Number(value);
                else if (action === "y") y = Number(value);
                else if (action === "rotate") rotation = ((rotation + 90) % 360) as typeof rotation;
                else if (action === "save") {
                    saving = true;
                    try {
                        const output: Equicord.ImageFrame[] = [];
                        const ticket = ++revision;
                        const width = Math.min(ratio === 1 ? 512 : 1000, Math.floor(4000 * Math.sqrt(ratio / frames.length)));
                        for (const frame of frames) {
                            if (ticket !== revision) return;
                            const rendered = await crop(frame, width);
                            rendered.delay = frame.delay;
                            output.push(rendered);
                        }
                        const animated = output.length > 1;
                        const bytes = animated ? await encodeGif(output) : await encodePng(output[0]);
                        if (ticket !== revision || !await saveBytes(kind.toLowerCase() + (animated ? ".gif" : ".png"), bytes)) return;
                        const id = entry.id;
                        if (settings.store.rememberCrop) await queued(async () => {
                            const stored = await readIndex();
                            const source = stored.find(item => item.id === id);
                            if (!source) return;
                            source.crop = { zoomRatio: zoom / 100, imageRotation: rotation, offsetRatio: { x: x / 100, y: y / 100 } };
                            await writeIndex(stored);
                        });
                        modal.close();
                        handleCapturedImage(dataUrl(bytes, animated ? "image/gif" : "image/png"), kind, false);
                    } finally {
                        saving = false;
                    }
                    return;
                } else return;
                if (action === "zoom" || action === "x" || action === "y") {
                    revision++;
                    previewTimer = setTimeout(() => {
                        void preview().catch(() => showToast?.("Could not preview this crop.", "danger"));
                    }, 90);
                } else await preview();
            } catch {
                showToast?.("Could not process this image.", "danger");
            }
        },
    });
}

const settings = definePluginSettings({
    pictures: {
        type: OptionType.COMPONENT,
        displayName: "Saved Pictures",
        render(): Equicord.UiNode {
            return {
                type: "row", wrap: true, gap: 6,
                children: Object.entries(KIND_NAMES).map(([id, name]) => ({
                    type: "button", id, label: name[0].toUpperCase() + name.slice(1), action: id, size: "small",
                })),
            };
        },
        onAction(action) {
            if (Object.hasOwn(KIND_NAMES, action)) void openShelf(action);
        },
    },
    librarySize: {
        type: OptionType.SLIDER,
        description: "How many pictures to keep on each shelf.",
        markers: [6, 12, 24, 48, 100],
        default: 24,
        stickToMarkers: true,
    },
    rememberCrop: {
        type: OptionType.BOOLEAN,
        description: "Restore the zoom and position you last used for a picture.",
        default: true,
    },
    forgetFraming: {
        type: OptionType.COMPONENT,
        description: "Drop every remembered crop and open each picture the way Discord would.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "bie-forget",
                label: "Forget remembered framing",
                icon: "icons/Crop.svg",
                variant: "secondary",
                action: "forget-framing",
            };
        },
        onAction(action: string) {
            if (action !== "forget-framing") return;
            confirmAction({
                title: "Forget every remembered crop?",
                body: "Your pictures stay. Each one opens unframed from now on, until you crop it again.",
                confirmText: "Forget",
                onConfirm() {
                    void forgetCrops()
                        .then(count => showToast?.(
                            count ? `Forgot the framing on ${pluralise(count, "picture")}` : "Nothing was framed",
                            "success",
                        ))
                        .catch(err => console.error("[BetterImageEditor] could not forget the remembered crops", err));
                },
            });
        },
    },
    saveCropped: {
        type: OptionType.BOOLEAN,
        description: "Keep a copy of each picture after you crop it.",
        default: true,
    },
    askBeforeSavingCropped: {
        type: OptionType.BOOLEAN,
        description: "Ask first, instead of keeping the cropped copy automatically.",
        default: false,
    },
    transfer: {
        type: OptionType.COMPONENT,
        description: "Carry your pictures, and how each one is framed, to another device.",
        render(): Equicord.UiNode {
            return {
                type: "row",
                gap: 8,
                children: [
                    { type: "button", id: "bie-export", label: "Export to a file", variant: "secondary", action: "export" },
                    { type: "button", id: "bie-import", label: "Import from a file", variant: "secondary", action: "import" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "export") void exportLibrary();
            else if (action === "import") void importLibrary();
        },
    },
    clearLibrary: {
        type: OptionType.COMPONENT,
        description: "Throw away every picture you have saved.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "bie-clear",
                label: "Clear saved pictures",
                icon: "icons/Trash.svg",
                variant: "danger_secondary",
                color: "danger",
                action: "clear-library",
            };
        },
        onAction(action: string) {
            if (action !== "clear-library") return;
            confirmAction({
                title: "Clear saved pictures?",
                body: "Every picture you have saved here goes, along with the crop remembered for each one. Discord's own archive and your current avatar and banner are not touched.",
                confirmText: "Clear",
                onConfirm() {
                    void clearLibraryStore().catch(err => console.error("[BetterImageEditor] could not clear the library", err));
                },
            });
        },
    },
});

const SELF_PROFILE_RE = /^\/users\/@me(?:\/profile)?(?:\?|$)/;
const GUILD_MEMBER_SELF_RE = /^\/guilds\/\d+\/members\/@me(?:\?|$)/;
const GUILD_PATCH_RE = /^\/guilds\/\d+(?:\?|$)/;

definePlugin({
    name: "BetterImageEditor",
    description: "Save pictures, reopen previous crops and export avatars and banners.",
    authors: [EquicordDevs.heart_menace],
    settings,

    onBeforeRestRequest(request) {
        if (request.method !== "PATCH" || !request.body || typeof request.body !== "object") return;
        const body = request.body as Record<string, unknown>;

        if (SELF_PROFILE_RE.test(request.url)) {
            if (isDataUrl(body.avatar) && body.avatar.startsWith("data:image/")) {
                handleCapturedImage(body.avatar, "AVATAR", true);
            }
            if (isDataUrl(body.banner) && body.banner.startsWith("data:image/")) {
                handleCapturedImage(body.banner, "BANNER", true);
            }
            return;
        }

        if (GUILD_MEMBER_SELF_RE.test(request.url)) {
            if (isDataUrl(body.avatar) && body.avatar.startsWith("data:image/")) {
                handleCapturedImage(body.avatar, "AVATAR", false);
            }
            if (isDataUrl(body.banner) && body.banner.startsWith("data:image/")) {
                handleCapturedImage(body.banner, "BANNER", false);
            }
            return;
        }

        if (GUILD_PATCH_RE.test(request.url)) {
            if (isDataUrl(body.icon) && body.icon.startsWith("data:image/")) {
                handleCapturedImage(body.icon, "GUILD_ICON", false);
            }
            if (isDataUrl(body.banner) && body.banner.startsWith("data:image/")) {
                handleCapturedImage(body.banner, "GUILD_BANNER", false);
            }
        }
    },
});
