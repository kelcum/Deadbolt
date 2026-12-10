const { OptionType, definePlugin, definePluginSettings, storage, userSettings, files, ui, notifications, messages, native } = equicord;

const STORAGE_KEY = "favoriteGifs";
const MEDIA_URL_RE = /https?:\/\/[^\s"'<>\\)\x00-\x1f]+/gi;
const GIF_LIKE_RE = /\.(?:gif|gifv|mp4|webm|webp)(?:\?|$)|tenor\.com|giphy\.com|discordapp\.(?:com|net)\/attachments|media\.tenor\.com/i;

function extractGifUrlsFromText(text: string): string[] {
    const found: string[] = [];
    const matches = text.match(MEDIA_URL_RE) ?? [];
    for (const raw of matches) {
        const cleaned = raw.replace(/[\x00-\x1f]+$/g, "");
        if (GIF_LIKE_RE.test(cleaned)) found.push(cleaned);
    }
    return found;
}

function extractGifUrlsFromProto(base64: unknown): string[] {
    if (typeof base64 !== "string" || !base64.trim()) return [];
    try {
        const decoded = atob(base64);
        return extractGifUrlsFromText(decoded);
    } catch {
        return [];
    }
}

function loadGifs(): string[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string") : [];
}

function addGifs(urls: string[]): number {
    const set = new Set(loadGifs());
    let added = 0;
    for (const u of urls) {
        if (!set.has(u)) {
            set.add(u);
            added++;
        }
    }
    if (added > 0) storage.set(STORAGE_KEY, [...set]);
    return added;
}

function harvestCurrentUserSettings(): void {
    const proto = userSettings.getProto();
    if (proto) addGifs(extractGifUrlsFromProto(proto));
    const all = userSettings.getAll();
    if (all) addGifs(extractGifUrlsFromText(JSON.stringify(all)));
}

function getAllGifUrls(): string[] {
    harvestCurrentUserSettings();
    return loadGifs();
}

async function saveAllGifs(): Promise<void> {
    const gifUrls = getAllGifUrls();
    if (gifUrls.length === 0) {
        notifications.show({ title: "Save Favorite GIFs", body: "No favorite GIFs found..?" });
        return;
    }
    const date = new Date().toISOString().split("T")[0];
    const filename = `favorite-gifs-${date}.txt`;
    try {
        const saved = await files.saveJson(filename, gifUrls.join("\n"));
        if (saved) {
            notifications.show({
                title: "Save Favorite GIFs",
                body: `Saved ${gifUrls.length} GIFs successfully as ${filename}`,
            });
        }
    } catch {
        notifications.show({ title: "Save Favorite GIFs", body: "Failed to save GIFs" });
    }
}

async function saveWorkingGifs(): Promise<void> {
    const gifUrls = getAllGifUrls();
    if (gifUrls.length === 0) {
        notifications.show({ title: "Save Favorite GIFs", body: "No favorite GIFs found?" });
        return;
    }

    notifications.show({
        title: "Save Favorite GIFs",
        body: `Testing ${gifUrls.length} GIFs.. This may take a moment...`,
    });

    const workingUrls: string[] = [];
    const CONCURRENCY = 8;
    let cursor = 0;
    const workers = Array.from({ length: Math.min(CONCURRENCY, gifUrls.length) }, async () => {
        while (cursor < gifUrls.length) {
            const url = gifUrls[cursor++];
            if (!url.startsWith("https://")) continue;
            try {
                const res = await fetch(url, { method: "GET" });
                if (res.ok) workingUrls.push(url);
            } catch {
                // broken or unreachable URL
            }
        }
    });
    await Promise.all(workers);

    if (workingUrls.length === 0) {
        notifications.show({
            title: "Save Favorite GIFs",
            body: "None of your saved GIFs appear to be working.",
        });
        return;
    }

    const date = new Date().toISOString().split("T")[0];
    const filename = `working-gifs-${date}.txt`;
    try {
        const saved = await files.saveJson(filename, workingUrls.join("\n"));
        if (saved) {
            notifications.show({
                title: "Save Favorite GIFs",
                body: `Filtered ${gifUrls.length - workingUrls.length} possibly broken GIFs. Saved ${workingUrls.length} working GIFs.`,
            });
        }
    } catch {
        notifications.show({ title: "Save Favorite GIFs", body: "Failed to save working GIFs" });
    }
}

let running = false;
let removeHeaderBtn: (() => void) | null = null;
let removeSettingsWatch: (() => void) | null = null;

function syncToolboxButton() {
    removeHeaderBtn?.();
    removeHeaderBtn = null;
    if (!running || !settings.store.showToolboxButton) return;
    removeHeaderBtn = ui.headerBar.add("save-favorite-gifs-toolbox", {
        icon: "icons/Gif.svg",
        label: "Save Favorite GIFs",
        tooltip: "Export favorited GIF URLs",
        onClick() {
            void saveAllGifs();
        },
    });
}

const settings = definePluginSettings({
    showToolboxButton: {
        description: "Show 'Save Favorite GIFs' button in Equicord Toolbox (Requires Reload)",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
        onChange: syncToolboxButton,
    },
});

definePlugin({
    name: "SaveFavoriteGIFs",
    description: "Export favorited GIF urls",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Emotes", "Utility"],
    settings,

    start() {
        running = true;
        harvestCurrentUserSettings();
        syncToolboxButton();
        removeSettingsWatch = userSettings.onChange(data => {
            if (typeof data?.settings === "string") {
                addGifs(extractGifUrlsFromProto(data.settings));
            }
        });
    },

    stop() {
        running = false;
        removeHeaderBtn?.();
        removeHeaderBtn = null;
        removeSettingsWatch?.();
        removeSettingsWatch = null;
    },

    gateway: {
        USER_SETTINGS_PROTO_UPDATE(data: Record<string, any>) {
            const proto = data?.settings?.proto ?? data?.proto;
            if (typeof proto === "string") addGifs(extractGifUrlsFromProto(proto));
        },
    },

    onBeforeRestRequest(req) {
        if (req.method === "PATCH" && req.url.includes("/users/@me/settings-proto") && req.body) {
            if (typeof req.body.settings === "string") {
                addGifs(extractGifUrlsFromProto(req.body.settings));
            }
            const raw = JSON.stringify(req.body);
            addGifs(extractGifUrlsFromText(raw));
        }
    },

    commands: [
        {
            name: "savegifs",
            description: "Save all favorite GIF urls to a file, or add a GIF URL manually",
            usage: "/savegifs [export | add <url>]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "add") {
                    const url = (ctx.args[1] || "").trim();
                    if (!/^https?:\/\/\S+$/i.test(url)) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /savegifs add <https://...>");
                        return { cancel: true };
                    }
                    addGifs([url]);
                    native.showToast?.(`Saved GIF (${loadGifs().length} total).`, "success");
                    return { cancel: true };
                }
                void saveAllGifs();
                return { cancel: true };
            },
        },
        {
            name: "saveworkinggifs",
            description: "Test all favorite GIFs and only save the ones that are still working",
            usage: "/saveworkinggifs",
            execute() {
                void saveWorkingGifs();
                return { cancel: true };
            },
        },
    ],
});
