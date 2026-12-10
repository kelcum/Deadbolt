import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages, RestAPI, native } = equicord;

const STORE_KEY = "FavoriteAnything_items";
const EXPIRY_THRESHOLD_MS = 60 * 60 * 1000;
const DISCORD_CDN_HOSTS = new Set([
    "cdn.discordapp.com",
    "media.discordapp.net",
    "images-ext-1.discordapp.net",
    "images-ext-2.discordapp.net",
]);

function isExpiringDiscordUrl(rawUrl: string): boolean {
    const parsed = URL.parse(rawUrl);
    if (!parsed || !DISCORD_CDN_HOSTS.has(parsed.hostname)) return false;
    const ex = parsed.searchParams.get("ex");
    if (!ex) return true;
    const expiryMs = parseInt(ex, 16) * 1000;
    return Number.isNaN(expiryMs) || expiryMs - EXPIRY_THRESHOLD_MS < Date.now();
}

async function refreshDiscordUrls(urls: string[]): Promise<Map<string, string>> {
    const map = new Map<string, string>();
    const toRefresh = urls.filter(isExpiringDiscordUrl);
    if (!toRefresh.length) return map;
    try {
        const res = await RestAPI.post<{ refreshed_urls?: { original: string; refreshed?: string | null; }[]; }>({
            url: "/attachments/refresh-urls",
            body: { attachment_urls: toRefresh.slice(0, 50) },
        });
        const list = res.body?.refreshed_urls;
        if (Array.isArray(list)) {
            let updated = false;
            for (const entry of list) {
                if (entry?.original && entry?.refreshed) {
                    map.set(entry.original, entry.refreshed);
                    for (const fav of favorites) {
                        if (fav.url === entry.original) {
                            fav.url = entry.refreshed;
                            updated = true;
                        }
                    }
                }
            }
            if (updated) persistFavorites();
        }
    } catch {
        // Keep original URLs if refresh fails
    }
    return map;
}

interface FavoriteEntry {
    url: string;
    filename: string;
    size?: number;
    contentType?: string;
}

let favorites: FavoriteEntry[] = [];
let active = false;
let currentRunId = 0;
const cleanups: (() => void)[] = [];

const settings = definePluginSettings({
    localThumbnails: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Generate file thumbnails locally instead of using an external service (placeholder.nin0.dev). Not compatible with mobile. Toggling this option will not affect existing favorites.",
    },
});

function filenameFromUrl(url: string): string {
    const parsed = URL.parse(url);
    const segment = parsed?.pathname.split("/").filter(Boolean).pop();
    if (!segment) return url;
    try {
        return decodeURIComponent(segment);
    } catch {
        return segment;
    }
}

function normalizeSearch(str: string): string {
    return str.normalize("NFD").replace(/[\u0300-\u036f]/g, "").normalize("NFKC").toLowerCase().trim();
}

function fuzzyScore(query: string, target: string): number | null {
    let qi = 0;
    let score = 0;
    for (let i = 0; i < target.length; i++) {
        if (target[i] === query[qi]) {
            score++;
            qi++;
        } else {
            score--;
        }
        if (qi === query.length) return score;
    }
    return null;
}

function persistFavorites(): void {
    void dataStore.set(STORE_KEY, favorites);
}

function extractEntries(rawMsg: Record<string, any> | undefined): FavoriteEntry[] {
    const msg = rawMsg?.message_snapshots?.[0]?.message ?? rawMsg;
    if (!msg) return [];
    const found: FavoriteEntry[] = [];
    const seen = new Set<string>();
    const add = (url: unknown, filename?: unknown, size?: unknown, contentType?: unknown) => {
        if (typeof url !== "string" || !url || seen.has(url)) return;
        seen.add(url);
        found.push({
            url,
            filename: typeof filename === "string" && filename ? filename : filenameFromUrl(url),
            size: typeof size === "number" ? size : undefined,
            contentType: typeof contentType === "string" ? contentType : undefined,
        });
    };

    if (Array.isArray(msg.attachments)) {
        for (const a of msg.attachments) {
            add(a?.url || a?.proxy_url, a?.title || a?.filename, a?.size, a?.content_type);
        }
    }
    if (Array.isArray(msg.embeds)) {
        for (const e of msg.embeds) {
            add(e?.image?.url || e?.video?.url || e?.thumbnail?.url, e?.title);
        }
    }
    const visitComponents = (nodes: any[]) => {
        for (const c of nodes) {
            if (!c || typeof c !== "object") continue;
            // Components V2 File (type 13) / Media Gallery (type 12)
            if (c.file?.url) add(c.file.url, c.name || c.file.filename, c.size, c.file.content_type);
            if (c.media?.url) add(c.media.url, c.description);
            if (Array.isArray(c.items)) visitComponents(c.items);
            if (Array.isArray(c.components)) visitComponents(c.components);
        }
    };
    if (Array.isArray(msg.components)) visitComponents(msg.components);

    return found;
}

async function toggleMessageFavorites(event: Equicord.UiClickEvent): Promise<void> {
    const msg = await getContextMessage(event);
    const items = extractEntries(msg);
    if (items.length > 0) {
        const urls = items.map(i => i.url);
        const allSaved = urls.every(u => favorites.some(f => f.url === u));
        if (allSaved) {
            favorites = favorites.filter(f => !urls.includes(f.url));
            persistFavorites();
            native.showToast?.(`FavoriteAnything: removed ${urls.length} attachment(s) (${favorites.length} remaining)`, "info");
        } else {
            let added = 0;
            for (const item of items) {
                if (!favorites.some(f => f.url === item.url)) {
                    favorites.push(item);
                    added++;
                }
            }
            persistFavorites();
            native.showToast?.(`FavoriteAnything: favorited ${added} attachment(s) (${favorites.length} total)`, "success");
        }
        return;
    }

    openFavoritesList();
}

function openFavoritesList(): void {
    if (!favorites.length) {
        native.showToast?.("FavoriteAnything: no favorites saved yet (hover a message or use /fav add <url>)", "info");
        return;
    }
    const lines = favorites.slice(0, 15).map((f, i) => `${i + 1}. ${f.filename} — ${f.url}`).join("\n");
    ui.modals.confirm({
        title: `FavoriteAnything (${favorites.length} Saved)`,
        body: `${lines}${favorites.length > 15 ? `\n...and ${favorites.length - 15} more` : ""}`,
        confirmText: "Copy All URLs",
        onConfirm() {
            native.copyToClipboard?.(favorites.map(f => f.url).join("\n"));
            native.showToast?.(`Copied ${favorites.length} favorite URL(s) to clipboard.`, "success");
        },
    });
}

definePlugin({
    name: "FavoriteAnything",
    description: "Favorite any image, video, or file attachment",
    tags: ["Chat", "Media", "Utility"],
    authors: [
        { name: "Davri", id: "457579346282938368" },
        { name: "nin0dev", id: "1395533040914141235" },
    ],
    settings,

    async start() {
        active = true;
        const runId = ++currentRunId;
        const saved = await dataStore.get<unknown[]>(STORE_KEY);
        if (!active || runId !== currentRunId) return;
        if (Array.isArray(saved)) {
            favorites = saved
                .map((item): FavoriteEntry | null => {
                    if (typeof item === "string" && item) {
                        return { url: item, filename: filenameFromUrl(item) };
                    }
                    if (item && typeof item === "object" && typeof (item as any).url === "string") {
                        const obj = item as any;
                        return {
                            url: obj.url,
                            filename: typeof obj.filename === "string" && obj.filename ? obj.filename : filenameFromUrl(obj.url),
                            size: typeof obj.size === "number" ? obj.size : undefined,
                            contentType: typeof obj.contentType === "string" ? obj.contentType : undefined,
                        };
                    }
                    return null;
                })
                .filter((x): x is FavoriteEntry => x !== null);
        }

        cleanups.push(
            ui.messagePopover.add("favorite-anything", {
                icon: "icons/StarOutline.svg",
                tooltip: "Toggle Favorite Attachments",
                label: "Favorite Attachment",
                onClick: toggleMessageFavorites,
            }),
            ui.contextMenus.add("message", {
                icon: "icons/Star.svg",
                id: "vc-favorite-anything",
                label: "Favorite Attachment",
                onClick: toggleMessageFavorites,
            }),
            ui.chatButtons.add("favorite-anything-picker", {
                icon: "icons/Folder.svg",
                label: "Favorite Files",
                tooltip: "Favorite Files",
                onClick: openFavoritesList,
            }),
        );
    },

    stop() {
        active = false;
        currentRunId++;
        while (cleanups.length) cleanups.pop()?.();
        favorites = [];
    },

    commands: [
        {
            name: "fav",
            description: "Add, search, send, list, or remove favorited attachment URLs",
            usage: "/fav <add|remove|search|send|list> [urlOrQuery]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const rest = ctx.args.slice(1).join(" ").trim();
                if (sub === "add" && rest) {
                    if (!favorites.some(f => f.url === rest)) {
                        favorites.push({ url: rest, filename: filenameFromUrl(rest) });
                        persistFavorites();
                    }
                    messages.sendBotMessage(ctx.channelId, `Favorited attachment (${favorites.length} total).`);
                } else if (sub === "remove" && rest) {
                    const before = favorites.length;
                    favorites = favorites.filter(f => f.url !== rest && f.filename.toLowerCase() !== rest.toLowerCase());
                    persistFavorites();
                    messages.sendBotMessage(
                        ctx.channelId,
                        favorites.length < before
                            ? `Removed favorite (${favorites.length} remaining).`
                            : `No favorite matching "${rest}" found.`,
                    );
                } else if (sub === "send" && rest) {
                    const idx = Number(rest);
                    let target: FavoriteEntry | undefined;
                    if (Number.isInteger(idx) && idx >= 1 && idx <= favorites.length) {
                        target = favorites[idx - 1];
                    } else {
                        const q = normalizeSearch(rest);
                        target = favorites
                            .map(item => ({ item, score: fuzzyScore(q, normalizeSearch(`${item.filename} ${item.url}`)) }))
                            .filter((r): r is { item: FavoriteEntry; score: number; } => r.score !== null)
                            .sort((a, b) => b.score - a.score)[0]?.item;
                    }
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, `No favorite matching "${rest}".`);
                        return { cancel: true };
                    }
                    void refreshDiscordUrls([target.url]).then(refreshed => {
                        const url = refreshed.get(target!.url) ?? target!.url;
                        return RestAPI.post({
                            url: `/channels/${ctx.channelId}/messages`,
                            body: { content: url },
                        });
                    }).catch(() => {
                        native.showToast?.(`Failed to send ${target!.filename}`, "critical");
                    });
                    return { cancel: true };
                } else if (sub === "search" && rest) {
                    const q = normalizeSearch(rest);
                    const matches = favorites
                        .map(item => ({ item, score: fuzzyScore(q, normalizeSearch(`${item.filename} ${item.url}`)) }))
                        .filter((r): r is { item: FavoriteEntry; score: number; } => r.score !== null)
                        .sort((a, b) => b.score - a.score)
                        .map(r => r.item);
                    if (matches.length) native.copyToClipboard?.(matches[0].url);
                    messages.sendBotMessage(
                        ctx.channelId,
                        matches.length
                            ? `Matches (${matches.length}, top URL copied):\n${matches.slice(0, 10).map(f => `• ${f.filename}: ${f.url}`).join("\n")}`
                            : `No favorites matching "${rest}".`,
                    );
                } else {
                    if (favorites.length) native.copyToClipboard?.(favorites.map(f => f.url).join("\n"));
                    messages.sendBotMessage(
                        ctx.channelId,
                        favorites.length
                            ? `Favorites (${favorites.length}):\n${favorites.slice(0, 10).map(f => `• ${f.filename}: ${f.url}`).join("\n")}`
                            : "No favorited attachments yet.",
                    );
                }
                return { cancel: true };
            },
        },
    ],
});
