const { OptionType, RestAPI, definePlugin, definePluginSettings, native, storage, userSettings, ui, messages } = equicord;

const providerOptions = [
    { label: "Tenor", value: "tenor" },
    { label: "Giphy", value: "giphy" },
    { label: "Klipy", value: "klipy" },
] as const;

type Provider = typeof providerOptions[number]["value"];

interface GifItem {
    id: string;
    provider: Provider;
    title: string;
    url: string;
    gifSrc?: string;
}

interface TrendingCategory {
    name: string;
    src: string;
}

// Public client keys matching upstream Equicord's tenor.ts & giphy.ts
const TENOR_KEY = "3Z0688EVWYKH";
const GIPHY_KEY = "Gc7131jiJuvI7IdN0HZ1D7nh0ow5BU6g";
const MAX_PAGE_SIZE = 50;

function getLocale(): string {
    return String(userSettings.get("locale", "en-US") || "en-US");
}

function getTenorLocale(): string {
    return getLocale().replace("-", "_").toLowerCase();
}

function getGiphyLang(): string {
    const locale = getLocale().toLowerCase();
    if (locale.startsWith("zh")) {
        return locale.includes("tw") || locale.includes("hant") ? "zh-TW" : "zh-CN";
    }
    return locale.split("-")[0] || "en";
}

function selectedProviders(): Provider[] {
    const saved = storage.get<Provider | Provider[]>("provider", ["tenor"]);
    const configured = Array.isArray(saved) ? saved : [saved];
    const valid = new Set<string>(providerOptions.map(o => o.value));
    const ordered: Provider[] = [];
    for (const p of configured) {
        if (typeof p === "string" && valid.has(p) && !ordered.includes(p as Provider)) {
            ordered.push(p as Provider);
        }
    }
    return ordered.length ? ordered : ["tenor"];
}

function primaryProvider(): Provider {
    return selectedProviders().find(p => p !== "klipy") ?? "klipy";
}

let active = false;
let searchId = 0;
let results: GifItem[] = [];
let cachedCategories: TrendingCategory[] | null = null;
let suggestions: string[] = [];
let selected = "0";
let query = "";

function normalizeGif(provider: Provider, id: unknown, title: unknown, url: unknown, gifSrc?: unknown): GifItem[] {
    if (typeof url !== "string" || !/^https:\/\/[^\s<>]+$/.test(url)) return [];
    const name = typeof title === "string" && title.trim() ? title.trim() : "GIF";
    const source = providerOptions.find(o => o.value === provider)?.label ?? provider;
    const safeId = typeof id === "string" || typeof id === "number" ? String(id) : url;
    const safeGifSrc = typeof gifSrc === "string" && /^https:\/\/[^\s<>]+$/.test(gifSrc) ? gifSrc : undefined;
    return [{ id: `${provider}:${safeId}`, provider, title: `${name} · ${source}`, url, gifSrc: safeGifSrc }];
}

async function fetchTenorPaginated(path: string, limit: number, extra: Record<string, string> = {}): Promise<GifItem[]> {
    const pageSize = Math.min(limit, MAX_PAGE_SIZE);
    const items: GifItem[] = [];
    const seen = new Set<string>();
    let pos = "";

    while (items.length < limit) {
        const params = new URLSearchParams({
            key: TENOR_KEY,
            locale: getTenorLocale(),
            limit: String(Math.min(limit - items.length, pageSize)),
            ...extra,
            ...(pos ? { pos } : {}),
        });
        const res = await fetch(`https://api.tenor.com/v1${path}?${params}`);
        if (!res.ok) throw new Error(`Tenor request failed (${res.status})`);
        const data = await res.json<{
            next?: string;
            results?: {
                id?: string;
                title?: string;
                h1_title?: string;
                itemurl?: string;
                media?: Array<Record<string, { url?: string; }>>;
            }[];
        }>();
        const page = Array.isArray(data.results) ? data.results : [];
        if (!page.length) break;

        const prevLen = items.length;
        for (const item of page) {
            const idKey = String(item.id ?? item.itemurl ?? "");
            if (!idKey || seen.has(idKey)) continue;
            seen.add(idKey);
            items.push(
                ...normalizeGif(
                    "tenor",
                    item.id,
                    item.title || item.h1_title,
                    item.itemurl,
                    item.media?.[0]?.gif?.url,
                ),
            );
            if (items.length >= limit) break;
        }
        if (items.length === prevLen) break;
        if (!data.next || data.next === pos) break;
        pos = data.next;
    }

    return items;
}

async function fetchGiphyPaginated(path: string, limit: number, extra: Record<string, string> = {}): Promise<GifItem[]> {
    const pageCount = Math.ceil(limit / MAX_PAGE_SIZE);
    const pages = await Promise.all(
        Array.from({ length: pageCount }, async (_, i) => {
            const offset = i * MAX_PAGE_SIZE;
            const params = new URLSearchParams({
                api_key: GIPHY_KEY,
                lang: getGiphyLang(),
                limit: String(Math.min(MAX_PAGE_SIZE, limit - offset)),
                offset: String(offset),
                ...extra,
            });
            const res = await fetch(`https://api.giphy.com/v1${path}?${params}`);
            if (!res.ok) throw new Error(`Giphy request failed (${res.status})`);
            const data = await res.json<{
                data?: {
                    id?: string;
                    title?: string;
                    url?: string;
                    images?: { original?: { url?: string; }; };
                }[];
            }>();
            return Array.isArray(data.data) ? data.data : [];
        }),
    );

    const unique = new Map<string, GifItem>();
    for (const item of pages.flat()) {
        for (const normalized of normalizeGif("giphy", item.id, item.title, item.url, item.images?.original?.url)) {
            if (!unique.has(normalized.id)) unique.set(normalized.id, normalized);
        }
    }
    return [...unique.values()].slice(0, limit);
}

async function searchProvider(provider: Provider, term: string, limit = 20): Promise<GifItem[]> {
    if (provider === "klipy") {
        const { body } = await RestAPI.get<{ id?: string; title?: string; url?: string; gif_src?: string; }[]>({
            url: term ? "/gifs/search" : "/gifs/trending-gifs",
            query: {
                ...(term ? { q: term } : {}),
                limit,
                locale: getLocale(),
                media_format: "gif",
            },
        });
        return (Array.isArray(body) ? body : []).flatMap(item =>
            normalizeGif(provider, item.id, item.title, item.url, item.gif_src)
        );
    }

    if (provider === "tenor") {
        return fetchTenorPaginated(term ? "/search" : "/trending", limit, term ? { q: term } : {});
    }

    return fetchGiphyPaginated(term ? "/gifs/search" : "/gifs/trending", limit, term ? { q: term } : {});
}

async function fetchCategories(provider: Provider = primaryProvider()): Promise<TrendingCategory[]> {
    try {
        if (provider === "tenor") {
            const params = new URLSearchParams({ key: TENOR_KEY, locale: getTenorLocale(), type: "featured" });
            const res = await fetch(`https://api.tenor.com/v1/categories?${params}`);
            if (!res.ok) return [];
            const data = await res.json<{ tags?: { searchterm?: string; image?: string; }[]; }>();
            return (data.tags ?? [])
                .filter((t): t is { searchterm: string; image: string; } => Boolean(t?.searchterm && t?.image))
                .map(t => ({ name: t.searchterm, src: t.image }));
        }
        if (provider === "giphy") {
            const params = new URLSearchParams({ api_key: GIPHY_KEY, lang: getGiphyLang() });
            const res = await fetch(`https://api.giphy.com/v1/gifs/categories?${params}`);
            if (!res.ok) return [];
            const data = await res.json<{ data?: { name?: string; gif?: { images?: { fixed_height?: { url?: string; }; }; }; }[]; }>();
            return (data.data ?? [])
                .map(c => ({ name: c.name ?? "", src: c.gif?.images?.fixed_height?.url ?? "" }))
                .filter(c => Boolean(c.name && c.src));
        }
        const { body } = await RestAPI.get<{ categories?: { name?: string; src?: string; }[]; }>({
            url: "/gifs/trending",
            query: { locale: getLocale(), media_format: "gif" },
        });
        return (body?.categories ?? [])
            .filter((c): c is { name: string; src: string; } => Boolean(c?.name && c?.src));
    } catch {
        return [];
    }
}

async function fetchSuggestions(term: string, provider: Provider = primaryProvider()): Promise<string[]> {
    if (!term || provider === "klipy") return [];
    try {
        if (provider === "tenor") {
            const params = new URLSearchParams({ key: TENOR_KEY, locale: getTenorLocale(), q: term, limit: "5" });
            const res = await fetch(`https://api.tenor.com/v1/search_suggestions?${params}`);
            if (!res.ok) return [];
            const data = await res.json<{ results?: string[]; }>();
            return Array.isArray(data.results) ? data.results.filter(s => typeof s === "string") : [];
        }
        const params = new URLSearchParams({ api_key: GIPHY_KEY, lang: getGiphyLang(), q: term, limit: "5" });
        const res = await fetch(`https://api.giphy.com/v1/gifs/search/tags?${params}`);
        if (!res.ok) return [];
        const data = await res.json<{ data?: { name?: string; }[]; }>();
        return (data.data ?? []).map(t => t.name ?? "").filter(Boolean);
    } catch {
        return [];
    }
}

function registerShare(item: GifItem, term: string) {
    const sep = item.id.indexOf(":");
    const provider = sep >= 0 ? item.id.slice(0, sep) : item.provider;
    const originalId = sep >= 0 ? item.id.slice(sep + 1) : item.id;
    if (provider === "tenor") {
        const params = new URLSearchParams({
            key: TENOR_KEY,
            locale: getTenorLocale(),
            id: originalId,
            q: term,
        });
        void fetch(`https://api.tenor.com/v1/registershare?${params}`).catch(() => {});
    } else if (provider === "klipy") {
        void RestAPI.post({ url: "/gifs/select", body: { id: originalId, q: term } }).catch(() => {});
    }
}

async function runSearch(term: string, opts?: { forcedProviders?: Provider[]; showModal?: boolean; limit?: number; }) {
    const request = ++searchId;
    const chosen = opts?.forcedProviders?.length ? opts.forcedProviders : selectedProviders();
    const limit = opts?.limit ?? 20;
    results = [];
    suggestions = [];
    selected = "0";

    const [settled, fetchedSuggestions] = await Promise.all([
        Promise.allSettled(chosen.map(provider => searchProvider(provider, term, limit))),
        term ? fetchSuggestions(term, chosen.find(p => p !== "klipy") ?? "klipy") : Promise.resolve([]),
    ]);
    if (!active || searchId !== request) return;

    suggestions = fetchedSuggestions;

    const pages = settled.flatMap(page => page.status === "fulfilled" ? [page.value] : []);
    const seen = new Set<string>();
    const maxLen = Math.max(0, ...pages.map(page => page.length));
    for (let row = 0; row < maxLen; row++) {
        for (const page of pages) {
            const item = page[row];
            if (item && !seen.has(item.url)) {
                seen.add(item.url);
                results.push(item);
            }
        }
    }

    const failed = chosen.filter((_, index) => settled[index].status === "rejected");
    if (!results.length) {
        native.showToast?.(
            failed.length ? "GIF search failed. Please check your network or selected providers." : "No matching GIFs found.",
            "info",
        );
        return;
    }

    if (opts?.showModal === false) {
        native.showToast?.(`Found ${results.length} GIF(s).`, "success");
        return;
    }

    const first = results[0];
    const providerLabels = chosen.map(p => providerOptions.find(o => o.value === p)?.label ?? p).join(", ");
    const suggestionLine = suggestions.length ? `\nSuggestions: ${suggestions.join(", ")}` : "";
    ui.modals.confirm({
        title: term ? `GIF Search · ${term}` : "Trending GIFs",
        body: `${results.length} results from ${providerLabels}.${suggestionLine}\nTop result: ${first.title}\n${first.url}`,
        confirmText: "Copy GIF Link",
        onConfirm() {
            if (!active || searchId !== request) return;
            registerShare(first, term);
            native.copyToClipboard?.(first.url);
            native.showToast?.("Copied GIF link to clipboard.", "success");
        },
    });
}

const settings = definePluginSettings({
    provider: {
        type: OptionType.COMPONENT,
        description: "Select GIF providers (Tenor, Giphy, Klipy) and search GIFs.",
        render(): Equicord.UiNode {
            const chosen = selectedProviders();
            const current = results[Number(selected)];
            return {
                type: "stack",
                gap: 8,
                children: [
                    ...providerOptions.map(option => ({
                        type: "switch" as const,
                        id: option.value,
                        label: option.label,
                        value: chosen.includes(option.value),
                        action: option.value,
                        disabled: chosen.length === 1 && chosen[0] === option.value,
                    })),
                    { type: "divider" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "input", id: "gif-query", value: query, placeholder: "Search GIFs (blank for trending)", action: "query" },
                            { type: "button", id: "gif-search", label: "Search", icon: "icons/MagnifyingGlass.svg", variant: "primary", action: "search", disabled: !active },
                            { type: "button", id: "gif-categories", label: "Categories", icon: "icons/Gif.svg", variant: "secondary", action: "categories", disabled: !active },
                        ],
                    },
                    ...(suggestions.length ? [
                        {
                            type: "row" as const,
                            gap: 6,
                            wrap: true,
                            children: suggestions.slice(0, 5).map((term, idx) => ({
                                type: "button" as const,
                                id: `gif-suggest-${idx}`,
                                label: term,
                                variant: "secondary" as const,
                                size: "small" as const,
                                action: `suggest:${term}`,
                            })),
                        },
                    ] : []),
                    ...(cachedCategories?.length ? [
                        {
                            type: "row" as const,
                            gap: 6,
                            wrap: true,
                            children: cachedCategories.slice(0, 8).map((cat, idx) => ({
                                type: "button" as const,
                                id: `gif-cat-${idx}`,
                                label: cat.name,
                                variant: "secondary" as const,
                                size: "small" as const,
                                action: `suggest:${cat.name}`,
                            })),
                        },
                    ] : []),
                    ...(results.length ? [
                        {
                            type: "select" as const,
                            id: "gif-result",
                            value: selected,
                            options: results.map((item, index) => ({ label: item.title, value: String(index) })),
                            action: "select",
                        },
                        {
                            type: "row" as const,
                            gap: 8,
                            children: [
                                { type: "button" as const, id: "gif-copy", label: "Copy link", icon: "icons/Copy.svg", action: "copy" },
                                { type: "button" as const, id: "gif-open", label: "Open GIF", icon: "icons/LinkExternalSmall.svg", variant: "secondary" as const, action: "open" },
                            ],
                        },
                    ] : []),
                    ...(current ? [{ type: "text" as const, text: current.url, color: "muted" as const }] : []),
                ],
            };
        },
        onAction(action: string, value?: string) {
            const option = providerOptions.find(p => p.value === action);
            if (option) {
                const next = selectedProviders().filter(p => p !== option.value);
                if (value === "true") next.push(option.value);
                if (next.length) {
                    storage.set("provider", next);
                    cachedCategories = null;
                    if (active) {
                        void fetchCategories().then(cats => {
                            if (active && cats.length) cachedCategories = cats;
                        });
                    }
                }
                return;
            }
            if (!active) return;
            if (action === "query") {
                query = value ?? "";
                return;
            }
            if (action === "search") {
                void runSearch(query.trim(), { showModal: false });
                return;
            }
            if (action === "categories") {
                void fetchCategories().then(cats => {
                    if (!active) return;
                    cachedCategories = cats;
                    native.showToast?.(
                        cats.length ? `Loaded ${cats.length} trending categories.` : "No trending categories available.",
                        cats.length ? "success" : "info",
                    );
                });
                return;
            }
            if (action.startsWith("suggest:")) {
                query = action.slice("suggest:".length);
                void runSearch(query, { showModal: false });
                return;
            }
            if (action === "select" && value != null && results[Number(value)]) {
                selected = value;
                return;
            }
            const item = results[Number(selected)];
            if (!item) return;
            if (action === "open") {
                registerShare(item, query.trim());
                native.openExternal?.(item.url);
            } else if (action === "copy") {
                registerShare(item, query.trim());
                native.copyToClipboard?.(item.url);
                native.showToast?.("Copied GIF link to clipboard.", "success");
            }
        },
    },
});

definePlugin({
    name: "GifProviderSwitcher",
    description: "Allows you to use Tenor or Giphy GIF search instead of Klipy",
    tags: ["Media", "Chat", "Emotes"],
    authors: [
        { name: "Lunascape", id: "383365021415243776" },
        { name: "V", id: "343383572805058560" },
    ],
    settings,

    start() {
        active = true;
        if (primaryProvider() !== "klipy") {
            void fetchCategories().then(cats => {
                if (active && cats.length) cachedCategories = cats;
            });
        }
    },

    stop() {
        active = false;
        searchId++;
        results = [];
        cachedCategories = null;
        suggestions = [];
        selected = "0";
        query = "";
    },

    commands: [
        {
            name: "gifsearch",
            usage: "/gifsearch [search term]",
            description: "Search selected GIF providers, or browse trending GIFs",
            execute(ctx) {
                query = ctx.rawArgs.trim();
                void runSearch(query, { showModal: true });
                return { cancel: true };
            },
        },
        {
            name: "gif-tenor",
            usage: "/gif-tenor <search term>",
            description: "Search Tenor for GIFs",
            execute(ctx) {
                query = ctx.rawArgs.trim();
                void runSearch(query, { forcedProviders: ["tenor"], showModal: true });
                return { cancel: true };
            },
        },
        {
            name: "gif-giphy",
            usage: "/gif-giphy <search term>",
            description: "Search Giphy for GIFs",
            execute(ctx) {
                query = ctx.rawArgs.trim();
                void runSearch(query, { forcedProviders: ["giphy"], showModal: true });
                return { cancel: true };
            },
        },
        {
            name: "gifcategories",
            usage: "/gifcategories",
            description: "List trending GIF categories from your active provider",
            execute(ctx) {
                void fetchCategories().then(cats => {
                    if (!active) return;
                    cachedCategories = cats;
                    if (!cats.length) {
                        messages.sendBotMessage(ctx.channelId, "No trending GIF categories found.");
                        return;
                    }
                    messages.sendBotMessage(
                        ctx.channelId,
                        `Trending GIF categories (${primaryProvider()}):\n${cats.slice(0, 15).map(c => `• ${c.name}`).join("\n")}`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
