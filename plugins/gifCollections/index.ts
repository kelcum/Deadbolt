import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { addExpressionPickerButton, updateExpressionPickerButton } from "@api/ExpressionPicker";
import { pickJson, saveJson } from "@api/Files";
import { isPluginEnabled } from "@api/PluginManager";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, FrecencyStore, MessageStore, PermissionStore, SelectedChannelStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs, PermissionsBits } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { addGifPickerButton, updateGifPickerButton } from "@api/GifPicker";
const DATA_COLLECTION_NAME = "gif-collections-collections";

const SortingOptions = {
    NAME: 1,
    CREATION_DATE: 2,
    MODIFIED_DATE: 3,
    MANUAL: 4,
} as const;

const VIDEO_EXTENSIONS = new Set(["mp4", "ogg", "webm", "avi", "wmv", "flv", "mov", "mkv", "m4v"]);
const AUDIO_EXTENSIONS = new Set(["mp3", "wav", "ogg", "aac", "m4a", "wma", "flac"]);

interface GifEntry {
    id: string;
    src: string;
    thumbnail?: string;
    url: string;
    width: number;
    height: number;
    addedAt?: number;
    channelId?: string;
    messageId?: string;
    attachmentId?: string;
}

interface GifCollection {
    type: "Category";
    name: string;
    src: string;
    format: 1 | 2;
    gifs: GifEntry[];
    createdAt?: number;
    lastUpdated?: number;
}

let collections: GifCollection[] = [];
let started = false;
let changingFavorite = false;

function getUrlExtension(url: string): string {
    try {
        const pathname = new URL(url).pathname;
        const dot = pathname.lastIndexOf(".");
        return dot !== -1 ? pathname.slice(dot + 1).toLowerCase() : "";
    } catch {
        return "";
    }
}

function isAudioUrl(url: string): boolean {
    const ext = getUrlExtension(url);
    return Boolean(ext && AUDIO_EXTENSIONS.has(ext));
}

function makeId(prefix: string): string {
    const rand = Math.random().toString(16).slice(2, 10);
    return `${prefix}${Date.now().toString(16)}-${rand}`;
}

function getFormat(url: string): 1 | 2 {
    try {
        const pathname = new URL(url).pathname;
        const dot = pathname.lastIndexOf(".");
        const ext = dot !== -1 ? pathname.slice(dot + 1).toLowerCase() : "";
        return VIDEO_EXTENSIONS.has(ext) ? 2 : 1;
    } catch {
        return 1;
    }
}

function stripPrefix(name: string): string {
    const prefix = settings.store.collectionPrefix || "gc:";
    return name.startsWith(prefix) ? name.slice(prefix.length) : name;
}

function withPrefix(name: string): string {
    const prefix = settings.store.collectionPrefix || "gc:";
    return name.startsWith(prefix) ? name : `${prefix}${name}`;
}

function normalizeGif(raw: any): GifEntry | null {
    if (typeof raw === "string" && raw.trim()) {
        const u = raw.trim();
        return { id: makeId(settings.store.itemPrefix || "gc-item:"), src: u, url: u, width: 256, height: 256, addedAt: Date.now() };
    }
    if (raw && typeof raw === "object" && (typeof raw.url === "string" || typeof raw.src === "string")) {
        const url = String(raw.url || raw.src);
        const src = String(raw.src || raw.url);
        return {
            id: typeof raw.id === "string" && raw.id ? raw.id : makeId(settings.store.itemPrefix || "gc-item:"),
            src,
            url,
            thumbnail: typeof raw.thumbnail === "string" && /^https:\/\//i.test(raw.thumbnail) ? raw.thumbnail : undefined,
            width: typeof raw.width === "number" ? raw.width : 256,
            height: typeof raw.height === "number" ? raw.height : 256,
            addedAt: typeof raw.addedAt === "number" ? raw.addedAt : undefined,
            channelId: typeof raw.channelId === "string" ? raw.channelId : undefined,
            messageId: typeof raw.messageId === "string" ? raw.messageId : undefined,
            attachmentId: typeof raw.attachmentId === "string" ? raw.attachmentId : undefined,
        };
    }
    return null;
}

function normalizeCollections(raw: unknown): GifCollection[] {
    if (!Array.isArray(raw)) return [];
    const out: GifCollection[] = [];
    for (const item of raw) {
        if (!item || typeof item !== "object" || typeof (item as any).name !== "string") continue;
        const c = item as any;
        const gifs = Array.isArray(c.gifs) ? c.gifs.map(normalizeGif).filter((g: GifEntry | null): g is GifEntry => g !== null) : [];
        const latestSrc = gifs.length ? gifs[gifs.length - 1].src : (c.src || settings.store.defaultEmptyCollectionImage);
        out.push({
            type: "Category",
            name: c.name,
            src: latestSrc,
            format: getFormat(latestSrc),
            gifs,
            createdAt: typeof c.createdAt === "number" ? c.createdAt : Date.now(),
            lastUpdated: typeof c.lastUpdated === "number" ? c.lastUpdated : Date.now(),
        });
    }
    return out;
}

function sortedCollections(): GifCollection[] {
    const sortType = Number(settings.store.collectionsSortType || SortingOptions.NAME);
    if (sortType === SortingOptions.MANUAL) return collections.slice();
    const sortOrder = settings.store.collectionsSortOrder === "desc" ? -1 : 1;
    return [...collections].sort((a, b) => {
        switch (sortType) {
            case SortingOptions.CREATION_DATE:
                return ((a.createdAt ?? 0) - (b.createdAt ?? 0)) * sortOrder;
            case SortingOptions.MODIFIED_DATE:
                return ((a.lastUpdated ?? 0) - (b.lastUpdated ?? 0)) * sortOrder;
            case SortingOptions.NAME:
            default:
                return stripPrefix(a.name).localeCompare(stripPrefix(b.name)) * sortOrder;
        }
    });
}

function saveCollections(): void {
    publish();
    void DataStore.set(DATA_COLLECTION_NAME, collections);
}

function isCdnUrlExpired(url: string): boolean {
    if (
        !url?.startsWith("https://cdn.discordapp.com")
        && !url?.startsWith("https://media.discordapp.net")
        && !url?.startsWith("https://images-ext-1.discordapp.net")
        && !url?.startsWith("https://images-ext-2.discordapp.net")
    ) return false;
    try {
        const ex = new URL(url).searchParams.get("ex");
        if (!ex) return false;
        return parseInt(ex, 16) * 1000 < Date.now();
    } catch {
        return false;
    }
}

async function refreshExpiredUrls(): Promise<number> {
    const expired = new Set<string>();
    for (const col of collections) {
        for (const gif of col.gifs) {
            if (isCdnUrlExpired(gif.src)) expired.add(gif.src);
            if (isCdnUrlExpired(gif.url)) expired.add(gif.url);
            if (gif.thumbnail && isCdnUrlExpired(gif.thumbnail)) expired.add(gif.thumbnail);
        }
    }
    const urls = [...expired];
    if (!urls.length) return 0;

    const refreshedMap: Record<string, string> = {};
    for (let i = 0; i < urls.length; i += 50) {
        const res = await RestAPI.post<{ refreshed_urls?: Array<{ original: string; refreshed: string }> }>({
            url: "/attachments/refresh-urls",
            body: { attachment_urls: urls.slice(i, i + 50) },
        }).catch(() => undefined);
        if (res?.ok && Array.isArray(res.body?.refreshed_urls)) {
            for (const entry of res.body.refreshed_urls) {
                refreshedMap[entry.original] = entry.refreshed;
            }
        }
    }

    let updated = 0;
    for (const col of collections) {
        let colDirty = false;
        for (const gif of col.gifs) {
            const newSrc = refreshedMap[gif.src] ?? gif.src;
            const newUrl = refreshedMap[gif.url] ?? gif.url;
            const thumbnail = gif.thumbnail && (refreshedMap[gif.thumbnail] ?? gif.thumbnail);
            if (newSrc !== gif.src || newUrl !== gif.url || thumbnail !== gif.thumbnail) {
                gif.src = newSrc;
                gif.url = newUrl;
                gif.thumbnail = thumbnail;
                updated++;
                colDirty = true;
            }
        }
        if (colDirty) {
            const latest = col.gifs[col.gifs.length - 1]?.src ?? settings.store.defaultEmptyCollectionImage;
            col.src = latest;
            col.format = getFormat(latest);
            col.lastUpdated = Date.now();
        }
    }
    if (updated > 0) saveCollections();
    return updated;
}

async function extractGifFromEvent(event: Equicord.UiClickEvent, attachmentId?: string): Promise<GifEntry | null> {
    const msg = event.channelId && event.messageId
        ? (MessageStore.getMessage(event.channelId, event.messageId) ?? await RestAPI.get<Record<string, any>[]>({
            url: `/channels/${event.channelId}/messages`,
            query: { around: event.messageId, limit: 1 },
        }).then(res => res.body?.find(m => m.id === event.messageId)).catch(() => undefined))
        : undefined;
    if (!attachmentId && Array.isArray(msg?.embeds)) {
        for (const e of msg.embeds) {
            if (e?.image?.url || e?.image?.proxy_url) {
                const url = e.image.url || e.image.proxy_url;
                if (isAudioUrl(url)) continue;
                return {
                    id: makeId(settings.store.itemPrefix || "gc-item:"),
                    src: e.image.proxy_url || e.image.url,
                    url,
                    width: e.image.width || 256,
                    height: e.image.height || 256,
                    addedAt: Date.now(),
                };
            }
            if (e?.video?.proxy_url || e?.video?.url) {
                const provider = String(e?.provider?.name || "").toLowerCase();
                const url = (provider === "tenor" || provider === "klipy") && e.url ? e.url : (e.video.url || e.video.proxy_url);
                if (isAudioUrl(url)) continue;
                return {
                    id: makeId(settings.store.itemPrefix || "gc-item:"),
                    src: e.video.proxy_url || e.video.url,
                    thumbnail: e.thumbnail?.proxy_url || e.thumbnail?.url,
                    url,
                    width: e.video.width || 256,
                    height: e.video.height || 256,
                    addedAt: Date.now(),
                };
            }
            if (e?.thumbnail?.proxy_url || e?.thumbnail?.url) {
                const url = e.thumbnail.url || e.thumbnail.proxy_url;
                if (isAudioUrl(url)) continue;
                return {
                    id: makeId(settings.store.itemPrefix || "gc-item:"),
                    src: e.thumbnail.proxy_url || e.thumbnail.url,
                    url,
                    width: e.thumbnail.width || 256,
                    height: e.thumbnail.height || 256,
                    addedAt: Date.now(),
                };
            }
        }
    }
    if (Array.isArray(msg?.attachments)) {
        for (const a of msg.attachments) {
            if (attachmentId && String(a?.id) !== attachmentId) continue;
            const ct = String(a?.content_type || "");
            const url = a?.url || a?.proxy_url;
            if (ct.startsWith("audio/") || (typeof url === "string" && isAudioUrl(url))) continue;
            if (typeof url === "string" && url) {
                return {
                    id: makeId(settings.store.itemPrefix || "gc-item:"),
                    src: a.proxy_url || a.url,
                    url: a.url || a.proxy_url,
                    width: a.width || 50,
                    height: a.height || 50,
                    addedAt: Date.now(),
                    channelId: event.channelId,
                    messageId: event.messageId,
                    attachmentId: a.id ? String(a.id) : undefined,
                };
            }
        }
    }
    if (!attachmentId && event.value && /^https?:\/\/\S+$/i.test(event.value) && !isAudioUrl(event.value)) {
        return {
            id: makeId(settings.store.itemPrefix || "gc-item:"),
            src: event.value,
            url: event.value,
            width: 256,
            height: 256,
            addedAt: Date.now(),
        };
    }
    return null;
}

function addGifToTargetCollection(target: GifCollection, gif: GifEntry, source?: GifCollection): boolean {
    if (settings.store.preventDuplicates && target.gifs.some(g => g.url === gif.url)) {
        showToast?.("This GIF is already in the collection", "danger");
        return false;
    }
    target.gifs.push(gif);
    target.src = gif.src;
    target.format = getFormat(gif.src);
    target.lastUpdated = Date.now();
    if (source) removeGif(source, gif);
    else saveCollections();
    showToast?.(`Added GIF to "${stripPrefix(target.name)}"`, "success");
    return true;
}

function doImportCollections(): void {
    void pickJson().then(raw => {
        if (!raw) return;
        try {
            const parsed = JSON.parse(raw);
            const list = Array.isArray(parsed) ? parsed : Array.isArray(parsed?.collections) ? parsed.collections : null;
            if (!list) {
                showToast?.("Failed to import collections: Invalid collections format", "danger");
                return;
            }
            collections = normalizeCollections(list);
            saveCollections();
            showToast?.("Collections imported successfully.", "success");
        } catch (err) {
            showToast?.(`Failed to import collections: ${String(err)}`, "danger");
        }
    });
}

function openCollections() {
    const channel = SelectedChannelStore.getChannelId();
    const paste = isPluginEnabled("GifPaste");
    let selected: GifCollection | undefined;
    let moving: GifEntry | undefined;
    let targets: GifCollection[] = [];
    let items: GifEntry[] = [];
    let page = 0;
    let sending = false;

    function contents() {
        const children: Equicord.UiNode[] = [];
        const footer: Equicord.CustomModalFooterButton[] = [];
        if (selected) footer.push({ label: "Back", action: "back", variant: "secondary" });
        targets = selected && !moving ? [] : sortedCollections().filter(c => c !== selected);
        const count = selected && !moving ? selected.gifs.length : targets.length;
        page = Math.max(0, Math.min(page, Math.ceil(count / 12) - 1));
        const offset = page * 12;
        if (page) footer.push({ label: "Previous", action: "prev" });
        if (offset + 12 < count) footer.push({ label: "Next", action: "next" });
        if (selected && !moving) {
            footer.push({ label: "Rename", action: "rename" }, { label: "Delete", action: "delete", variant: "danger" });
            items = selected.gifs.slice(offset, offset + 12);
            for (const [i, gif] of items.entries()) {
                children.push({
                    type: "row", align: "center", gap: 8, children: [
                        { type: "image", src: gif.src || gif.thumbnail || gif.url, animated: true, video: getFormat(gif.src) === 2, width: 96, height: 72, radius: 4 },
                        { type: "text", text: `${gif.width} x ${gif.height}`, color: "muted" },
                        { type: "button", id: `send-${i}`, label: paste ? "Insert" : "Send", action: `send:${i}`, disabled: !channel || channel === "0" },
                        { type: "button", id: `copy-${i}`, label: "Copy Link", action: `copy:${i}`, variant: "secondary" },
                        { type: "button", id: `move-${i}`, label: "Move", action: `move:${i}`, variant: "secondary", disabled: collections.length < 2 },
                        { type: "button", id: `remove-${i}`, label: "Remove", action: `remove:${i}`, variant: "danger" },
                    ],
                });
            }
        } else {
            targets = targets.slice(offset, offset + 12);
            for (const [i, col] of targets.entries()) {
                children.push({
                    type: "row", align: "center", gap: 12, action: `open:${i}`, children: [
                        { type: "image", src: col.src || col.gifs.at(-1)?.thumbnail || settings.store.defaultEmptyCollectionImage, animated: true, video: getFormat(col.src) === 2, width: 80, height: 56, radius: 4 },
                        { type: "text", text: stripPrefix(col.name), weight: 600 },
                        { type: "text", text: String(col.gifs.length), color: "muted" },
                    ],
                });
            }
        }
        if (!children.length) children.push({ type: "text", text: selected ? "No GIFs" : "Add a GIF from its context menu." });
        return {
            title: moving ? "Move GIF to" : selected ? stripPrefix(selected.name) : "GIF Collections",
            body: { type: "scroll" as const, maxHeight: 450, gap: 8, children },
            footer,
        };
    }

    const modal = openModal({
        ...contents(), size: "lg",
        async onAction(action) {
            if (!started || sending) return;
            if (selected && !collections.includes(selected)) return modal.close();
            const [kind, index] = action.split(":");
            const source = selected;
            const gif = items[Number(index)];
            if (kind === "next" || kind === "prev") {
                page += kind === "next" ? 1 : -1;
            } else if (kind === "back") {
                if (!moving) selected = undefined;
                moving = undefined;
                page = 0;
            } else if (kind === "open") {
                const target = targets[Number(index)];
                if (!target || !collections.includes(target)) return;
                if (moving && source) {
                    if (!source.gifs.includes(moving) || !addGifToTargetCollection(target, moving, source)) return;
                    moving = undefined;
                } else selected = target;
                page = 0;
            } else if (source && kind === "rename") {
                let name = stripPrefix(source.name);
                const rename = openModal({
                    title: "Rename Collection", size: "sm",
                    body: { type: "input", id: "gc-rename", value: name, action: "name" },
                    footer: [{ label: "Save", action: "save" }],
                    onAction(key, value) {
                        if (key === "name") name = value ?? "";
                        if (key !== "save" || !name.trim() || !collections.includes(source)) return;
                        const full = withPrefix(name.trim());
                        if (collections.some(c => c !== source && c.name === full)) {
                            showToast?.("That collection already exists", "danger");
                            return;
                        }
                        source.name = full;
                        source.lastUpdated = Date.now();
                        saveCollections();
                        rename.close();
                        modal.update(contents());
                    },
                });
                return;
            } else if (source && (kind === "delete" || kind === "remove")) {
                if (kind === "remove" && !source.gifs.includes(gif)) return;
                function remove() {
                    if (!source || !collections.includes(source)) return;
                    if (kind === "delete") {
                        collections = collections.filter(c => c !== source);
                        selected = undefined;
                        page = 0;
                        saveCollections();
                    } else removeGif(source, gif);
                    modal.update(contents());
                }
                if (settings.store.stopWarnings) remove();
                else confirmAction({
                    title: kind === "delete" ? "Delete Collection" : "Remove GIF",
                    body: kind === "delete" ? `Delete "${stripPrefix(source.name)}" and its GIFs?` : "Remove this GIF from the collection?",
                    confirmText: kind === "delete" ? "Delete" : "Remove", onConfirm: remove,
                });
                return;
            } else if (source && gif && source.gifs.includes(gif)) {
                if (kind === "copy") return void copyToClipboard?.(gif.url);
                if (kind === "move") {
                    moving = gif;
                    page = 0;
                } else if (kind === "send" && channel && channel !== "0") {
                    if (SelectedChannelStore.getChannelId() !== channel || !/^https:\/\/[^\s<>]+$/i.test(gif.url)) {
                        showToast?.("Check the selected channel and GIF link.", "danger");
                        return;
                    }
                    if (paste || isPluginEnabled("GifPaste")) {
                        equicord.composer.insertText(gif.url);
                        modal.close();
                        return;
                    }
                    sending = true;
                    try {
                        const res = await RestAPI.post({ url: `/channels/${channel}/messages`, body: { content: gif.url, allowed_mentions: { parse: [] } } });
                        if (!res.ok) throw new Error();
                        modal.close();
                    } catch {
                        showToast?.("Could not send GIF.", "danger");
                    } finally {
                        sending = false;
                    }
                    return;
                }
            }
            modal.update(contents());
        },
    });
}

function removeGif(source: GifCollection, gif: GifEntry) {
    source.gifs = source.gifs.filter(g => g !== gif);
    source.src = source.gifs.at(-1)?.src ?? settings.store.defaultEmptyCollectionImage;
    source.format = getFormat(source.src);
    source.lastUpdated = Date.now();
    saveCollections();
}

function openCreateCollectionModal(gif?: GifEntry): void {
    editor?.close();
    let name = "";
    const modal = openModal({
        title: "Create Collection",
        onClose() { if (editor === modal) editor = undefined; },
        size: "sm",
        body: {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: "Collection Name", weight: 600 },
                { type: "input", id: "gc-create-name", value: "", action: "name" },
            ],
        },
        footer: [{ id: "gc-create", label: "Create", variant: "primary", action: "create" }],
        onAction(action, value) {
            if (editor !== modal || !started) return;
            if (action === "name") {
                name = value ?? "";
                return;
            }
            name = name.trim();
            if (action !== "create" || !stripPrefix(name).trim()) return;
            const fullName = withPrefix(name);
            if (collections.some(c => c.name === fullName)) {
                showToast?.("That collection already exists", "danger");
                return;
            }
            collections.push({
                type: "Category",
                name: fullName,
                src: gif?.src ?? settings.store.defaultEmptyCollectionImage,
                format: gif ? getFormat(gif.src) : 1,
                gifs: gif ? [gif] : [],
                createdAt: Date.now(),
                lastUpdated: Date.now(),
            });
            saveCollections();
            modal.close();
        },
    });
    editor = modal;
}

const addCollectionPatch: NavContextMenuPatchCallback = (children, { channelId, messageId, attachmentId, navId, emojiId }) => {
    if (navId === "image-context" && (!channelId || !messageId || emojiId)) return;
    const token = generation;
    const msg = channelId && messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
    if (msg) {
        const media = msg.attachments?.some((a: Record<string, any>) =>
            (!attachmentId || a.id === attachmentId) && (/^(image|video)\//.test(a.content_type) || /\.(gif|webp|png|jpe?g|mp4|webm)$/i.test(a.filename || (a.url || a.proxy_url || "").split(/[?#]/, 1)[0])));
        if (!media && (attachmentId || !msg.embeds?.some((e: Record<string, any>) => e.image || e.video || e.thumbnail))) return;
    }
    const rows: Equicord.ContextMenuChildItem[] = [];
    if (settings.store.showCopyImageLink) {
        rows.push({
            id: "copy-image-link",
            label: "Copy Image Link",
            async onClick(event) {
                const gif = await extractGifFromEvent(event, attachmentId);
                if (!gif) return;
                copyToClipboard?.(gif.url);
                showToast?.("Image link copied to clipboard", "success");
            },
        });
    }
    rows.push({
        id: "add-to-collection",
        label: "Add To Collection",
        children: [
            ...sortedCollections().map(col => ({
                id: col.name,
                label: stripPrefix(col.name),
                async onClick(event: Equicord.UiClickEvent) {
                    const gif = await extractGifFromEvent(event, attachmentId);
                    if (token !== generation || !started) return;
                    const target = collections.find(c => c === col);
                    if (gif && target) addGifToTargetCollection(target, gif);
                },
            })),
            ...(collections.length ? [{ type: "separator" as const }] : []),
            {
                id: "create-collection",
                label: "Create Collection",
                async onClick(event: Equicord.UiClickEvent) {
                    const gif = await extractGifFromEvent(event, attachmentId);
                    if (gif && token === generation && started) openCreateCollectionModal(gif);
                },
            },
        ],
    });
    const group = findGroupChildrenByChildId(["open-native-link", "copy-link"], children);
    if (group) group.push(...rows);
    else children.push(rows);
};

const PICKER = "gif-collections";
let removeGifPicker: (() => void) | undefined;
let removePicker: (() => void) | undefined;
let selected: GifCollection | undefined;
let generation = 0;
let revision = 0;
let holdTimer: ReturnType<typeof setTimeout> | undefined;
let manager: Equicord.CustomModalHandle | undefined;
let editor: Equicord.CustomModalHandle | undefined;
let visible: { collection: GifCollection; gif?: GifEntry }[] = [];
const sending = new Set<GifEntry>();

function validLink(link: string) {
    return /^https:\/\/[^\s<>]+$/i.test(link) && URL.parse(link)?.protocol === "https:";
}

function updatePickerLayout() {
    const onlyCollections = settings.store.onlyShowCollections;
    updateGifPickerButton(PICKER, { onlyCollections });
    publish();
}

function publish() {
    if (!started || !removePicker) return;
    if (selected && !collections.includes(selected)) selected = undefined;
    const current = selected;
    const folders = sortedCollections();
    revision++;
    visible = current
        ? current.gifs.slice().reverse().map(gif => ({ collection: current, gif }))
        : folders.map(collection => ({ collection }));
    const favorites = FrecencyStore.getCurrentValue?.()?.favoriteGifs?.gifs;
    const pickerActions = current
        ? [{ action: "back", label: "Collections" }]
        : [{ action: "create", label: "New collection" }];
    updateExpressionPickerButton(PICKER, {
        mediaKind: "gif", pickerActions,
        onlyShowCollections: settings.store.onlyShowCollections,
        categories: folders.map((c, i) => ({
            name: stripPrefix(c.name), action: "folder:" + revision + ":" + i,
            src: validLink(c.src) && c.format === 1 ? c.src : undefined,
            video: validLink(c.src) && c.format === 2 ? c.src : undefined,
        })),
        heading: current ? stripPrefix(current.name) : "GIF Collections",
        emptyLabel: current ? "Add a GIF from the message menu" : "Create a collection to get started",
        items: visible.map(({ collection, gif }, index) => {
            const link = gif?.src ?? collection.src;
            const video = getFormat(link) === 2;
            const src = validLink(link) ? link : undefined;
            return {
                kind: "gif", id: "gc-" + revision + "-" + index,
                width: gif?.width, height: gif?.height, favorite: !!gif && !!favorites?.[gif.url],
                folder: !gif, label: gif ? "GIF " + (index + 1) : stripPrefix(collection.name),
                src: video ? undefined : src, video: video ? src : undefined,
                manageable: true, removable: !!gif, removeLabel: "Remove from collection",
            };
        }),
    });
}

function touch(collection: GifCollection) {
    collection.lastUpdated = Date.now();
    collection.src = collection.gifs.at(-1)?.src ?? settings.store.defaultEmptyCollectionImage;
    collection.format = getFormat(collection.src);
}

function removeItem(collection: GifCollection, gif?: GifEntry) {
    const token = generation;
    const remove = () => {
        if (!started || token !== generation || !collections.includes(collection)) return;
        if (gif) {
            const index = collection.gifs.indexOf(gif);
            if (index < 0) return;
            collection.gifs.splice(index, 1);
            touch(collection);
        } else {
            collections.splice(collections.indexOf(collection), 1);
        }
        manager?.close();
        saveCollections();
    };
    if (settings.store.stopWarnings) remove();
    else confirmAction({
        title: gif ? "Remove GIF?" : "Delete collection?",
        body: gif ? "Remove this GIF from " + stripPrefix(collection.name) + "?" : "Delete " + stripPrefix(collection.name) + " and all its saved GIFs?",
        confirmText: gif ? "Remove" : "Delete", onConfirm: remove,
    });
}

function manage(collection: GifCollection, selectedGif?: GifEntry) {
    manager?.close();
    let name = stripPrefix(collection.name);
    const destinations = sortedCollections().filter(c => c !== collection);
    let destination = 0;
    const body = (): Equicord.UiNode => {
        if (!selectedGif) return { type: "stack", gap: 10, children: [
            { type: "input", id: "gc-name", value: name, action: "name", placeholder: "Collection name" },
            { type: "button", id: "rename", action: "rename", label: "Save", variant: "primary" },
        ] };
        const children: Equicord.UiNode[] = [];
        if (destinations.length) {
            children.push({
                type: "select", id: "gc-destination", action: "destination", value: String(destination),
                options: destinations.map((c, i) => ({ value: String(i), label: stripPrefix(c.name) })),
            });
            children.push({ type: "row", gap: 6, children: [
                { type: "button", id: "move", action: "move", label: "Move", disabled: !destinations.length },
                { type: "button", id: "duplicate", action: "duplicate", label: "Copy to collection", disabled: !destinations.length },
            ] });
        }
        children.push({ type: "row", gap: 6, children: [
            { type: "button", id: "copy", action: "copy", label: "Copy link" },
            { type: "button", id: "remove", action: "remove", label: "Remove GIF", variant: "critical-secondary" },
        ] });
        return { type: "stack", gap: 8, children };
    };
    const modal: Equicord.CustomModalHandle = openModal({
        size: "sm", title: selectedGif ? "GIF actions" : "Edit collection", body: body(),
        onAction(action, value) {
            if (manager !== modal || !collections.includes(collection)) return;
            const gif = selectedGif;
            if (action === "name") {
                name = String(value ?? "");
                return;
            }
            if (action === "rename") {
                const updated = withPrefix(name.trim());
                if (!stripPrefix(updated).trim() || collections.some(c => c !== collection && c.name === updated)) {
                    showToast?.("Choose a unique collection name.", "warning");
                    return;
                }
                collection.name = updated;
                touch(collection);
                saveCollections();
                modal.close();
                return;
            }
            if (action === "delete") return removeItem(collection);
            if (!gif || !collection.gifs.includes(gif)) return;
            if (action === "destination" && destinations[Number(value)]) destination = Number(value);
            if (action === "remove") return removeItem(collection, gif);
            if (action === "copy") {
                const ok = copyToClipboard?.(gif.url);
                showToast?.(ok ? "Link copied" : "Copy failed", ok ? "success" : "critical");
            }
            if (action === "move" || action === "duplicate") {
                const target = destinations[destination];
                if (!target || !collections.includes(target)) return;
                if (settings.store.preventDuplicates && target.gifs.some(item => item.url === gif.url)) {
                    showToast?.("That collection already contains this GIF.", "warning");
                    return;
                }
                if (action === "duplicate") {
                    target.gifs.push({ ...gif, id: makeId(settings.store.itemPrefix || "gc-item:"), addedAt: Date.now() });
                } else {
                    target.gifs.push(gif);
                    collection.gifs.splice(collection.gifs.indexOf(gif), 1);
                    touch(collection);
                }
                touch(target);
                saveCollections();
                modal.close();
                return;
            }
            modal.update({ body: body() });
        },
        onClose() {
            if (manager === modal) manager = undefined;
        },
    });
    manager = modal;
}

async function onPickerAction({ action, channelId }: Equicord.UiClickEvent) {
    if (!started) return;
    if (action === "open") {
        updatePickerLayout();
        void refreshExpiredUrls();
        return;
    }
    if (action === "hold") {
        clearTimeout(holdTimer);
        holdTimer = setTimeout(() => { if (started) updateExpressionPickerButton(PICKER, { hold: Date.now() }); }, 370);
        return;
    }
    const change = /^(edit|delete|move)-folder:(\d+):(\d+)(?::(\d+))?$/.exec(action ?? "");
    if (change && Number(change[2]) === revision) {
        const order = sortedCollections();
        const from = Number(change[3]);
        const item = order[from];
        if (!item) return;
        if (change[1] === "edit") return manage(item);
        if (change[1] === "delete") return removeItem(item);
        const to = Number(change[4]);
        if (!order[to] || to === from) return;
        order.splice(to, 0, ...order.splice(from, 1));
        settings.store.collectionsSortType = SortingOptions.MANUAL;
        collections = order;
        return saveCollections();
    }
    const folder = /^folder:(\d+):(\d+)$/.exec(action ?? "");
    if (folder && Number(folder[1]) === revision) {
        selected = sortedCollections()[Number(folder[2])];
        const opened = selected;
        if (!FrecencyStore.getCurrentValue?.()) void FrecencyStore.load?.().then(() => {
            if (opened && selected === opened) publish();
        }).catch(() => {});
        return publish();
    }
    if (action === "create") return openCreateCollectionModal();
    if (action === "manage" && selected) return manage(selected);
    if (action === "back") {
        selected = undefined;
        return publish();
    }
    const match = /^(pick|remove|manage|star):gc-(\d+)-(\d+)$/.exec(action ?? "");
    if (!match || Number(match[2]) !== revision) return;
    const item = visible[Number(match[3])];
    if (!item || !collections.includes(item.collection)) return;
    const { gif, collection } = item;
    if (match[1] === "manage") return manage(collection, gif);
    if (!gif) {
        selected = collection;
        return publish();
    }
    if (match[1] === "remove") return removeItem(collection, gif);
    if (match[1] === "star") {
        if (changingFavorite || !validLink(gif.url) || !validLink(gif.src)) return;
        const token = generation;
        changingFavorite = true;
        try {
            const favorite = !(await FrecencyStore.load()).favoriteGifs.gifs[gif.url];
            if (token !== generation) return;
            await FrecencyStore.setFavoriteGif({ url: gif.url, src: gif.src, width: gif.width, height: gif.height, format: getFormat(gif.src), favorite });
            if (token === generation) publish();
        } catch {
            if (token === generation) showToast?.("Could not update GIF favourites", "danger");
        } finally {
            changingFavorite = false;
        }
        return;
    }
    if (!channelId || channelId === "0" || SelectedChannelStore.getChannelId() !== channelId || sending.has(gif)) return;
    const channel = ChannelStore.getChannel(channelId);
    if (!channel || !validLink(gif.url) || ![1, 3].includes(channel.type) && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)) {
        showToast?.("Cannot send this GIF here.", "warning");
        return;
    }
    const token = generation;
    sending.add(gif);
    try {
        if (isCdnUrlExpired(gif.url)) await refreshExpiredUrls();
        if (token !== generation || !collections.includes(collection) || !collection.gifs.includes(gif) || SelectedChannelStore.getChannelId() !== channelId) return;
        if (!validLink(gif.url) || isCdnUrlExpired(gif.url)) throw new Error();
        if (isPluginEnabled("GifPaste")) {
            equicord.composer.insertText(gif.url);
            return;
        }
        const response = await RestAPI.post({ url: "/channels/" + channelId + "/messages", body: { content: gif.url, allowed_mentions: { parse: [] } } });
        if (!response.ok) throw new Error();
    } catch {
        if (token === generation) showToast?.("Could not send this GIF.", "critical");
    } finally {
        sending.delete(gif);
    }
}

const settings = definePluginSettings({
    itemPrefix: {
        description: "The prefix for gif items.",
        type: OptionType.STRING,
        default: "gc-item:",
        restartNeeded: true,
    },
    collectionPrefix: {
        description: "The prefix for collections.",
        type: OptionType.STRING,
        default: "gc:",
        restartNeeded: true,
    },
    onlyShowCollections: {
        description: "Hide suggested categories below your collections. Favourites and Trending GIFs stay visible.",
        type: OptionType.BOOLEAN,
        default: false,
        onChange: updatePickerLayout,
    },
    stopWarnings: {
        description: "Skip deletion confirmation dialogs.",
        type: OptionType.BOOLEAN,
        default: false,
    },
    showCopyImageLink: {
        description: "Show copy image link option in context menus.",
        type: OptionType.BOOLEAN,
        default: false,
    },
    preventDuplicates: {
        description: "Prevent adding the same GIF to a collection multiple times.",
        type: OptionType.BOOLEAN,
        default: false,
    },
    defaultEmptyCollectionImage: {
        description: "The image shown when a collection has no images.",
        type: OptionType.STRING,
        default: "https://c.tenor.com/YEG33HsLEaIAAAAC/parksandrec-oops.gif",
    },
    collectionsSortType: {
        description: "The type of sorting for collections.",
        type: OptionType.NUMBER,
        default: SortingOptions.NAME,
        hidden: true,
    },
    collectionsSortOrder: {
        description: "The order of sorting for collections.",
        type: OptionType.STRING,
        default: "asc",
        hidden: true,
    },
    collectionsSort: {
        type: OptionType.COMPONENT,
        description: "Decide how to sort collections.",
        render(): Equicord.UiNode {
            return {
                type: "card",
                gap: 8,
                bordered: true,
                children: [
                    { type: "heading", title: "Sort Collections", description: `Choose a sorting criteria for your ${collections.length} collection(s)` },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "select",
                                id: "gifcol-sort-type",
                                value: String(settings.store.collectionsSortType || SortingOptions.NAME),
                                grow: true,
                                options: [
                                    { label: "Manual", value: String(SortingOptions.MANUAL) },
                                    { label: "Sort By: Name", value: String(SortingOptions.NAME) },
                                    { label: "Sort By: Creation Date", value: String(SortingOptions.CREATION_DATE) },
                                    { label: "Sort By: Modified Date", value: String(SortingOptions.MODIFIED_DATE) },
                                ],
                                action: "sort-type",
                            },
                            {
                                type: "select",
                                id: "gifcol-sort-order",
                                value: settings.store.collectionsSortOrder || "asc",
                                grow: true,
                                options: [
                                    { label: "Ascending", value: "asc" },
                                    { label: "Descending", value: "desc" },
                                ],
                                action: "sort-order",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "sort-type" && value) {
                const parsed = Number(value);
                if (parsed === SortingOptions.MANUAL || parsed === SortingOptions.NAME || parsed === SortingOptions.CREATION_DATE || parsed === SortingOptions.MODIFIED_DATE) {
                    settings.store.collectionsSortType = parsed;
                    publish();
                }
            } else if (action === "sort-order" && (value === "asc" || value === "desc")) {
                settings.store.collectionsSortOrder = value;
                publish();
            }
        },
    },
    importGifs: {
        type: OptionType.COMPONENT,
        description: "Import collections.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "import-gifs",
                label: "Import Collections",
                icon: "icons/Upload.svg",
                variant: "secondary",
                action: "import",
            };
        },
        onAction(action: string) {
            if (action !== "import") return;
            if (collections.length > 0) {
                confirmAction({
                    title: "Are you sure?",
                    body: "Importing collections will overwrite your current collections.",
                    confirmText: "Import",
                    onConfirm: doImportCollections,
                });
            } else {
                doImportCollections();
            }
        },
    },
    exportGifs: {
        type: OptionType.COMPONENT,
        description: "Export collections.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "export-gifs",
                label: "Export Collections",
                icon: "icons/Download.svg",
                variant: "secondary",
                action: "export",
            };
        },
        onAction(action: string) {
            if (action === "export") {
                void saveJson("gif-collections.json", JSON.stringify({ collections }, null, 4));
            }
        },
    },
    resetCollections: {
        type: OptionType.COMPONENT,
        description: "Reset collections.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "reset-gifs",
                label: "Reset Collections",
                icon: "icons/Trash.svg",
                variant: "danger",
                action: "reset",
            };
        },
        onAction(action: string) {
            if (action !== "reset") return;
            confirmAction({
                title: "Are you sure?",
                body: "Resetting collections will remove all your collections.",
                confirmText: "Reset",
                onConfirm() {
                    collections = [];
                    saveCollections();
                    showToast?.("GifCollections: reset all collections", "success");
                },
            });
        },
    },
});

definePlugin({
    name: "GifCollections",
    description: "Allows you to create collections of gifs.",
    tags: ["Chat", "Emotes"],
    authors: [Devs.creations],
    settings,
    toolboxActions: { "GIF Collections": openCollections },

    contextMenus: {
        "message": addCollectionPatch,
        "image-context": addCollectionPatch,
        "gif-picker": addCollectionPatch,
    },

    async start() {
        const token = ++generation;
        started = true;
        const saved = await DataStore.get<unknown>(DATA_COLLECTION_NAME);
        if (!started || token !== generation) return;
        collections = normalizeCollections(saved);
        removePicker = addExpressionPickerButton(PICKER, { label: "GIF Collections", onAction: onPickerAction });
        removeGifPicker = addGifPickerButton(PICKER, {
            label: "GIF Collections",
            onlyCollections: settings.store.onlyShowCollections,
            onAction(event) {
                if (event.action === "collections") openCollections();
            },
        });
        updatePickerLayout();
        void refreshExpiredUrls();
    },

    stop() {
        started = false;
        clearTimeout(holdTimer);
        generation++;
        removeGifPicker?.();
        removeGifPicker = undefined;
        removePicker?.();
        removePicker = undefined;
        manager?.close();
        editor?.close();
        manager = editor = undefined;
        selected = undefined;
        visible = [];
        sending.clear();
    },
});
