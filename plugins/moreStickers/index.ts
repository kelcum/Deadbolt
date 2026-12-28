import { addChatBarButton } from "@api/ChatButtons";
import * as DataStore from "@api/DataStore";
import { pickFiles, saveJson } from "@api/Files";
import { canvas, decode, encodeGif, encodePng } from "@api/Images";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { SelectedChannelStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

type Sticker = {
    id: string;
    image: string;
    title: string;
    stickerPackId: string;
    filename?: string;
    isAnimated?: boolean;
};

type StickerPackMeta = {
    id: string;
    title: string;
    author?: { name: string; url?: string; };
    logo: Sticker;
    dynamic?: { version?: string; refreshUrl: string; authHeaders?: Record<string, string>; };
};

type StickerPack = StickerPackMeta & { stickers: Sticker[]; };

type LineSticker = {
    id: string;
    animationUrl?: string;
    staticUrl: string;
    stickerPackId: string;
};

type LineStickerPack = {
    title: string;
    author: { name: string; url: string; };
    id: string;
    mainImage: LineSticker;
    stickers: LineSticker[];
};

type LineKind = "sticker" | "emoji";

const PACKS_KEY = "MoreStickers:Packs";
const PACKS_KEY_OLD = "Vencord-MoreStickers-Packs";
const RECENT_STICKERS_KEY = "MoreStickers:RecentStickers";
const RECENT_STICKERS_KEY_OLD = "Vencord-MoreStickers-RecentStickers";
const lineUrlRe = /^https:\/\/store\.line\.me\/(sticker|emoji)shop\/product\/([a-z0-9]+)\/.*$/;
const tabs = ["Add from URL", "Add from HTML", "Add from File", "Misc"];

let tab = tabs[0];
let addStickerUrl = "";
let addStickerHtml = "";
let stickerPackMetas: StickerPackMeta[] = [];
let isV1 = false;
let removeButton: (() => void) | undefined;
let picker: Equicord.CustomModalHandle | undefined;
let generation = 0;

function decodeHtml(text: string): string {
    return text.replace(/&(?:quot|amp|lt|gt|apos|#39|#34);/g, token => ({
        "&quot;": '"',
        "&amp;": "&",
        "&lt;": "<",
        "&gt;": ">",
        "&apos;": "'",
        "&#39;": "'",
        "&#34;": '"',
    })[token] ?? token);
}

function preview(tag: string | undefined): any {
    return JSON.parse(decodeHtml(/\bdata-preview=(["'])(.*?)\1/.exec(tag ?? "")?.[2] ?? "null"));
}

function parseHtml(html: string, kind: LineKind): LineStickerPack {
    const tags = [...html.matchAll(/<[a-z][^>]*>/gi)].map(m => m[0]);
    const mainImage = preview(tags.find(t => /\bref=["']?mainImage\b/.test(t))) as LineSticker;
    const { id } = mainImage;

    const itemRe = kind === "emoji" ? /\bclass=["'][^"']*\bFnStickerPreviewItem\b/ : /\bdata-test=["']sticker-item["']/;
    const stickers = tags
        .filter(t => itemRe.test(t))
        .map(preview)
        .filter(x => x !== null)
        .map(x => ({ ...x, stickerPackId: id })) as LineSticker[];

    const title = new RegExp(`data-test=["']?${kind}-name-title["']?[^>]*>([^<]*)`).exec(html);
    const author = new RegExp(`<[^>]*data-test=["']?${kind}-author["']?[^>]*>([^<]*)`).exec(html);
    return {
        title: title ? decodeHtml(title[1]) : "null",
        author: {
            name: author ? decodeHtml(author[1]) : "null",
            url: "https://store.line.me/" + (author ? decodeHtml(/\bhref=(["'])(.*?)\1/.exec(author[0])?.[2] ?? "null") : "null"),
        },
        id,
        mainImage,
        stickers,
    };
}

function convert(sp: LineStickerPack, kind: LineKind): StickerPack {
    const packId = (id: string) => (kind === "emoji" ? "MoreStickers:Line:Emoji-Pack:" : "MoreStickers:Line:Pack:") + id;
    const convertSticker = (s: LineSticker): Sticker => ({
        id: (kind === "emoji" ? "MoreStickers:Line-Emoji:" : "MoreStickers:Line:Sticker:") + s.stickerPackId + ":" + s.id,
        image: s.animationUrl || s.staticUrl,
        title: s.id,
        stickerPackId: packId(s.stickerPackId),
        isAnimated: !!s.animationUrl,
    });
    return {
        id: packId(sp.id),
        title: sp.title,
        author: sp.author,
        logo: convertSticker(sp.mainImage),
        stickers: sp.stickers.map(convertSticker),
    };
}

async function saveStickerPack(sp: StickerPack, packsKey = PACKS_KEY): Promise<void> {
    sp.title = sp.title === "null" ? sp.id.match(/\d+/)?.[0] ?? sp.id : sp.title;
    const meta: StickerPackMeta = { id: sp.id, title: sp.title, author: sp.author, logo: sp.logo, dynamic: sp.dynamic };
    await Promise.all([
        DataStore.set(sp.id, sp),
        DataStore.update<StickerPackMeta[]>(packsKey, packs => packs?.some(p => p.id === sp.id)
            ? packs.map(p => p.id === sp.id ? meta : p)
            : [...packs ?? [], meta]),
    ]);
}

async function deleteStickerPack(id: string, packsKey = PACKS_KEY): Promise<void> {
    await Promise.all([
        DataStore.del(id),
        DataStore.update<Sticker[]>(RECENT_STICKERS_KEY, stickers => (stickers ?? []).filter(s => s.stickerPackId !== id)),
        DataStore.update<StickerPackMeta[]>(packsKey, packs => (packs ?? []).filter(p => p.id !== id)),
    ]);
}

async function refreshStickerPackMetas(): Promise<void> {
    stickerPackMetas = await DataStore.get<StickerPackMeta[]>(PACKS_KEY) ?? [];
    isV1 = stickerPackMetas.length === 0 && (await DataStore.get<StickerPackMeta[]>(PACKS_KEY_OLD) ?? []).length > 0;
}

function migrateSticker(oldSticker: Sticker): Sticker {
    for (const [oldPrefix, newPrefix] of [["Vencord-MoreStickers-Line-Sticker", "MoreStickers:Line:Sticker:"], ["Vencord-MoreStickers-Line-Emoji", "MoreStickers:Line:Emoji:"]]) {
        if (!oldSticker.id.startsWith(oldPrefix)) continue;
        const [stickerPackId, stickerId] = oldSticker.id.replace(oldPrefix, "").split("-", 2);
        return { ...oldSticker, id: newPrefix + stickerPackId + ":" + stickerId };
    }
    return { ...oldSticker };
}

const settings = definePluginSettings({
    promptToUpload: {
        type: OptionType.BOOLEAN,
        description: "Insert a sticker link into the draft instead of uploading the image",
        default: false,
    },
    packs: {
        type: OptionType.COMPONENT,
        description: "Packs",
        render(): Equicord.UiNode {
            const sections: Record<string, Equicord.UiNode[]> = {
                "Add from URL": [
                    { type: "heading", title: "Add Sticker Pack from URL" },
                    { type: "text", text: "Currently LINE stickers/emojis supported only." },
                    {
                        type: "row",
                        children: [
                            { type: "text", text: "Get Telegram stickers with " },
                            { type: "row", action: "open-converter", children: [{ type: "text", text: "MoreStickersConverter", color: "link" }] },
                            { type: "text", text: "." },
                        ],
                    },
                    { type: "input", id: "more-stickers-url", value: addStickerUrl, placeholder: "Sticker Pack URL", action: "url" },
                    ...(addStickerUrl && !lineUrlRe.test(addStickerUrl) ? [{ type: "text", text: "Invalid URL", color: "danger" } as Equicord.UiNode] : []),
                    { type: "button", id: "more-stickers-insert", label: "Insert", size: "small", action: "insert-url" },
                ],
                "Add from HTML": [
                    { type: "heading", title: "Add Sticker Pack from HTML" },
                    { type: "text", text: "When encountering errors while adding a sticker pack, you can try to add it using the HTML source code of the sticker pack page." },
                    { type: "text", text: "This applies to stickers which are region locked / OS locked / etc." },
                    { type: "text", text: "The region LINE recognized may vary from the region you are in due to the CORS proxy we're using." },
                    { type: "input", id: "more-stickers-html", value: addStickerHtml, multiline: true, placeholder: "Paste HTML here", action: "html" },
                    { type: "button", id: "more-stickers-insert-html", label: "Insert from HTML", size: "small", action: "insert-html" },
                ],
                "Add from File": [
                    { type: "heading", title: "Add Sticker Pack from File" },
                    { type: "button", id: "more-stickers-open-file", label: "Open Sticker Pack File", size: "small", action: "open-file" },
                ],
                "Misc": [
                    { type: "heading", title: "Misc tools" },
                    {
                        type: "row",
                        gap: 8,
                        align: "center",
                        children: [
                            { type: "button", id: "more-stickers-export", label: "Export Sticker Packs", size: "small", action: "export" },
                            ...(isV1 ? [{ type: "button", id: "more-stickers-migrate", label: "Migrate from v1", size: "small", action: "migrate" } as Equicord.UiNode] : []),
                        ],
                    },
                ],
            };
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "tabs", items: tabs.map(k => ({ id: k, label: k })), active: tab, action: "tab" },
                    ...sections[tab],
                    ...(stickerPackMetas.length ? [{ type: "divider" }, { type: "heading", title: "Stickers Management" }] satisfies Equicord.UiNode[] : []),
                    {
                        type: "row",
                        gap: 8,
                        wrap: true,
                        children: stickerPackMetas.map(meta => ({
                            type: "stack",
                            gap: 4,
                            width: 96,
                            children: [
                                ...(meta.logo?.image ? [{ type: "image", src: meta.logo.image, width: 96, height: 96 } as Equicord.UiNode] : []),
                                {
                                    type: "row",
                                    gap: 4,
                                    align: "center",
                                    children: [
                                        { type: "text", text: meta.title, flexGrow: 1 },
                                        { type: "button", id: `more-stickers-delete-${meta.id}`, label: "", tooltip: "Delete", icon: "icons/Trash.svg", color: "danger", size: "small", action: `delete:${meta.id}` },
                                    ],
                                },
                            ],
                        })),
                    },
                ],
            };
        },
        async onAction(action: string, value?: string) {
            if (action.startsWith("tab:")) tab = action.slice(4);
            if (action === "url") addStickerUrl = value ?? "";
            if (action === "html") addStickerHtml = value ?? "";
            if (action === "open-converter") openExternal?.("https://github.com/lekoOwO/MoreStickersConverter");

            if (action === "insert-url") {
                const match = lineUrlRe.exec(addStickerUrl);
                let errorMessage = match ? "" : "Invalid URL";
                if (match) {
                    try {
                        const kind = match[1] as LineKind;
                        const res = await fetch(`https://store.line.me/${kind}shop/product/${match[2]}/en`);
                        await saveStickerPack(convert(parseHtml(await res.text(), kind), kind));
                    } catch (e: any) {
                        errorMessage = e.message;
                    }
                }
                addStickerUrl = "";
                await refreshStickerPackMetas();
                showToast?.(errorMessage || "Sticker Pack added", errorMessage ? "critical" : "success");
            }

            if (action === "insert-html") {
                const kind: LineKind | null = addStickerHtml.includes('data-test="emoji-name-title"')
                    ? "emoji"
                    : addStickerHtml.includes('data-test="sticker-name-title"') ? "sticker" : null;
                let errorMessage = kind ? "" : "This is not a LINE sticker or emoji page";
                if (kind) {
                    try {
                        await saveStickerPack(convert(parseHtml(addStickerHtml, kind), kind));
                    } catch (e: any) {
                        errorMessage = e.message;
                    }
                }
                addStickerHtml = "";
                await refreshStickerPackMetas();
                showToast?.(errorMessage || "Sticker Pack added", errorMessage ? "critical" : "success");
            }

            if (action === "open-file") {
                try {
                    const file = (await pickFiles({ accept: ".stickerpack,.stickerpacks,.json" }))?.[0];
                    if (!file) return;
                    const fileJson = JSON.parse(new TextDecoder().decode(file.bytes));
                    for (const stickerPack of Array.isArray(fileJson) ? fileJson : [fileJson]) {
                        await saveStickerPack(stickerPack);
                    }
                    showToast?.("Sticker Packs added", "success");
                } catch (e: any) {
                    showToast?.(e.message, "critical");
                }
                await refreshStickerPackMetas();
            }

            if (action === "export") {
                const result: StickerPack[] = [];
                for (const meta of await DataStore.get<StickerPackMeta[]>(PACKS_KEY) ?? []) {
                    const sp = await DataStore.get<StickerPack>(meta.id);
                    if (sp) result.push(sp);
                }
                if (await saveJson("MoreStickers.stickerpacks", JSON.stringify(result))) {
                    showToast?.("Sticker Packs exported", "success");
                }
            }

            if (action === "migrate") {
                if ((await DataStore.get<StickerPackMeta[]>(PACKS_KEY) ?? []).length > 0) {
                    showToast?.("New sticker packs already exist, migration not needed", "critical");
                    return;
                }

                const oldPackMetas = await DataStore.get<StickerPackMeta[]>(PACKS_KEY_OLD) ?? [];
                if (oldPackMetas.length === 0) {
                    showToast?.("Old sticker packs not found, nothing to migrate", "critical");
                    return;
                }

                for (const oldStickerPackMeta of oldPackMetas) {
                    try {
                        const oldStickerPack = await DataStore.get<StickerPack>(oldStickerPackMeta.id);
                        if (!oldStickerPack) continue;
                        const oldId = oldStickerPack.id;
                        const newStickerPack: StickerPack = {
                            ...oldStickerPack,
                            id: oldId.startsWith("Vencord-MoreStickers-Line-Pack")
                                ? "MoreStickers:Line:Pack:" + oldId.replace("Vencord-MoreStickers-Line-Pack-", "")
                                : oldId.startsWith("Vencord-MoreStickers-Line-Emoji-Pack")
                                    ? "MoreStickers:Line:Emoji:Pack:" + oldId.replace("Vencord-MoreStickers-Line-Emoji-Pack-", "")
                                    : oldId,
                            logo: migrateSticker(oldStickerPack.logo),
                            stickers: oldStickerPack.stickers.map(migrateSticker),
                        };

                        try {
                            await saveStickerPack(newStickerPack, PACKS_KEY);
                            await deleteStickerPack(oldStickerPackMeta.id, PACKS_KEY_OLD);
                        } catch {
                            await deleteStickerPack(newStickerPack.id, PACKS_KEY);
                        }
                    } catch {
                        showToast?.(`Migration failed: ${oldStickerPackMeta.title} (${oldStickerPackMeta.id})`, "critical");
                    }
                }

                if ((await DataStore.get<StickerPackMeta[]>(PACKS_KEY_OLD) ?? []).length === 0) {
                    await DataStore.del(PACKS_KEY_OLD);
                }

                const oldRecentStickers = await DataStore.get<Sticker[]>(RECENT_STICKERS_KEY_OLD) ?? [];
                if (oldRecentStickers.length > 0) {
                    await DataStore.set(RECENT_STICKERS_KEY, oldRecentStickers.map(migrateSticker));
                    await DataStore.del(RECENT_STICKERS_KEY_OLD);
                }

                showToast?.("Sticker Pack Migration Complete", "success");
                await refreshStickerPackMetas();
            }

            if (action.startsWith("delete:")) {
                try {
                    await deleteStickerPack(action.slice(7));
                    showToast?.("Sticker Pack deleted", "success");
                    await refreshStickerPackMetas();
                } catch (e: any) {
                    showToast?.(e.message, "critical");
                }
            }
        },
    },
});

definePlugin({
    name: "MoreStickers",
    description: "Adds sticker packs from other social media platforms. (e.g. LINE)",
    tags: ["Chat", "Emotes", "Media"],
    authors: [EquicordDevs.Leko, Devs.Arjix],
    settings,

    async start() {
        removeButton = addChatBarButton("more-stickers", {
            chat: "main",
            icon: "icons/StickerPlus.svg",
            tooltip: "More Stickers",
            async onClick({ channelId }) {
                if (!channelId || channelId !== SelectedChannelStore.getChannelId()) return;
                picker?.close();
                const token = ++generation;
                const current = () => token === generation && channelId === SelectedChannelStore.getChannelId();
                await refreshStickerPackMetas();
                const recent = await DataStore.get<Sticker[]>(RECENT_STICKERS_KEY) ?? [];
                if (!current()) return;
                const options = stickerPackMetas.map(pack => ({ label: pack.title, value: pack.id }));
                if (recent.length) options.unshift({ label: "Recent", value: "recent" });
                if (!options.length) {
                    showToast?.("Add a pack in More Stickers settings.", "info");
                    return;
                }
                let packId = options[0].value;
                let stickers = packId === "recent" ? recent : (await DataStore.get<StickerPack>(packId))?.stickers ?? [];
                if (!current()) return;
                let page = 0;
                let busy = false;
                function body(): Equicord.UiNode {
                    const children: Equicord.UiNode[] = [
                        { type: "select", id: "pack", value: packId, options, action: "pack" },
                    ];
                    const visible = stickers.slice(page * 20, page * 20 + 20);
                    if (!visible.length) children.push({ type: "text", text: "No stickers in this pack." });
                    for (let i = 0; i < visible.length; i += 5) {
                        children.push({
                            type: "row", gap: 6, wrap: true,
                            children: visible.slice(i, i + 5).map((sticker, j) => {
                                const id = "sticker-" + (page * 20 + i + j);
                                return {
                                    type: "button", id, action: id, label: String(page * 20 + i + j + 1), tooltip: sticker.title,
                                    image: sticker.image, imageSize: 64,
                                };
                            }),
                        });
                    }
                    if (stickers.length > 20) children.push({
                        type: "row", gap: 8, children: [
                            { type: "button", id: "prev", label: "Previous", action: "prev", disabled: page === 0 },
                            { type: "text", text: `${page + 1} / ${Math.ceil(stickers.length / 20)}` },
                            { type: "button", id: "next", label: "Next", action: "next", disabled: (page + 1) * 20 >= stickers.length },
                        ],
                    });
                    return { type: "stack", gap: 8, children };
                }
                const modal = picker = openModal({
                    title: "More Stickers", body: body(),
                    onClose() {
                        if (picker === modal) {
                            generation++;
                            picker = undefined;
                        }
                    },
                    async onAction(action, value) {
                        if (!current() || busy) return;
                        busy = true;
                        try {
                            if (action === "pack" && value && options.some(option => option.value === value)) {
                                packId = value;
                                stickers = packId === "recent" ? recent : (await DataStore.get<StickerPack>(packId))?.stickers ?? [];
                                page = 0;
                            } else if (action === "prev" && page) page--;
                            else if (action === "next" && (page + 1) * 20 < stickers.length) page++;
                            else if (action.startsWith("sticker-")) {
                                const sticker = stickers[Number(action.slice(8))];
                                if (!sticker || !/^https:\/\/[^\s<>]+$/i.test(sticker.image))
                                    throw new Error("Invalid sticker link.");
                                const draft = equicord.composer.getDraft(channelId);
                                if (settings.store.promptToUpload || draft) {
                                    equicord.composer.insertText((draft && !/\s$/.test(draft) ? " " : "") + sticker.image);
                                } else {
                                    const response = await fetch(sticker.image);
                                    if (!response.ok) throw new Error("Could not load the sticker.");
                                    const frames = await decode(await response.bytes());
                                    if (!frames.length) throw new Error("Empty sticker image.");
                                    for (const [index, image] of frames.entries()) {
                                        if (!current()) return;
                                        const scale = 160 / Math.max(image.width, image.height);
                                        const width = Math.max(1, Math.round(image.width * scale));
                                        const height = Math.max(1, Math.round(image.height * scale));
                                        const resized = await canvas(160, 160, [{ image, x: 0, y: 0, width, height }]);
                                        frames[index] = { ...resized, delay: image.delay };
                                    }
                                    const animated = frames.length > 1;
                                    const bytes = animated ? await encodeGif(frames) : await encodePng(frames[0]);
                                    if (!current()) return;
                                    const filename = animated ? "sticker.gif" : "sticker.png";
                                    const url = "/channels/" + channelId;
                                    const reserve = await RestAPI.post({
                                        url: url + "/attachments", body: { files: [{ id: "0", filename, file_size: bytes.length }] },
                                    });
                                    const slot = reserve.body?.attachments?.[0];
                                    if (!current()) return;
                                    if (!reserve.ok || !slot?.upload_url || !slot.upload_filename) throw new Error("Cannot attach stickers here.");
                                    const put = await fetch(slot.upload_url, { method: "PUT", body: bytes });
                                    if (!current()) return;
                                    if (!put.ok) throw new Error("Sticker upload failed.");
                                    const sent = await RestAPI.post({
                                        url: url + "/messages",
                                        body: { attachments: [{ id: "0", filename, uploaded_filename: slot.upload_filename }] },
                                    });
                                    if (!sent.ok) throw new Error("Could not send the sticker.");
                                }
                                modal.close();
                                await DataStore.update<Sticker[]>(RECENT_STICKERS_KEY, previous =>
                                    [sticker, ...(previous ?? []).filter(s => s.id !== sticker.id)].slice(0, 16));
                                return;
                            }
                            if (current()) modal.update({ body: body() });
                        } catch (error) {
                            if (current()) showToast?.(error instanceof Error ? error.message : "Could not load the sticker.", "danger");
                        } finally {
                            busy = false;
                        }
                    },
                });
            },
        });
        await refreshStickerPackMetas();
    },

    stop() {
        generation++;
        removeButton?.();
        picker?.close();
        picker = undefined;
    },
});
