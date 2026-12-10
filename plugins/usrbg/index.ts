const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages, stores, native } = equicord;

const API_URL = "https://usrbg.is-hardly.online/users";
const CACHE_KEY = "usrbg-database";

interface UsrbgData {
    endpoint: string;
    bucket: string;
    prefix: string;
    users: Record<string, string>;
}

const settings = definePluginSettings({
    nitroFirst: {
        description: "Banner to use if both Nitro and USRBG banners are present",
        type: OptionType.SELECT,
        options: [
            { label: "Nitro banner", value: true, default: true },
            { label: "USRBG banner", value: false },
        ],
        onChange(value) {
            if (running) ui.profileSections.update("usrbg-banner", { nitroFirst: value });
        },
    },
    voiceBackground: {
        description: "Use USRBG banners as voice chat backgrounds",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
        onChange(value) {
            if (running) ui.profileSections.update("usrbg-banner", { voiceBackground: value });
        },
    },
});

let db: UsrbgData | null = null;
let removeProfileSection: (() => void) | null = null;
let running = false;

function getBannerUrl(userId: string): string | null {
    if (!db?.users?.[userId]) return null;
    const etag = db.users[userId];
    return `${db.endpoint}/${db.bucket}/${db.prefix}${userId}?${etag}`;
}

async function loadDatabase(): Promise<void> {
    const cached = await dataStore.get<UsrbgData>(CACHE_KEY);
    if (!running) return;
    if (cached && typeof cached === "object" && cached.users) {
        db = cached;
    }
    try {
        const res = await fetch(API_URL);
        if (!running) return;
        if (res.ok) {
            const parsed = await res.json<UsrbgData>();
            if (!running) return;
            if (parsed && parsed.users) {
                db = parsed;
                await dataStore.set(CACHE_KEY, parsed);
            }
        }
    } catch {
        // Offline / unreachable: keep cached database if present.
    }
}

definePlugin({
    name: "USRBG",
    description: "Displays user banners from USRBG, allowing anyone to get a banner without Nitro",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "katlyn", id: "250322741406859265" },
        { name: "pylix", id: "492949202121261067" },
        { name: "TheKodeToad", id: "706152404072267788" },
    ],
    settings,

    start() {
        running = true;
        removeProfileSection = ui.profileSections.add("usrbg-banner", {
            icon: "icons/Image.svg",
            label: "USRBG Banner",
            tooltip: "Look up user's USRBG banner",
            nitroFirst: settings.store.nitroFirst,
            voiceBackground: settings.store.voiceBackground,
            onClick(event) {
                const targetId = event.userId || stores.me()?.id || "";
                if (!targetId) {
                    native.showToast?.("USRBG: no user selected.", "warning");
                    return;
                }
                const user = stores.user(targetId);
                const displayName = user?.global_name || user?.username || targetId;
                const remoteBanner = getBannerUrl(targetId);
                const hash = user?.banner;
                const nitroBanner = typeof hash === "string" && hash
                    ? `https://cdn.discordapp.com/banners/${targetId}/${hash}.${hash.startsWith("a_") ? "gif" : "png"}`
                    : null;
                const url = settings.store.nitroFirst ? nitroBanner || remoteBanner : remoteBanner || nitroBanner;
                if (url) {
                    ui.modals.confirm({
                        title: `USRBG Banner — ${displayName}`,
                        body: `Banner URL:\n${url}\n\nPriority: ${settings.store.nitroFirst ? "Nitro first" : "USRBG first"}`,
                        confirmText: "Copy & Open Banner",
                        onConfirm() {
                            native.copyToClipboard?.(url);
                            native.openExternal?.(url);
                            native.showToast?.(`USRBG: copied banner URL for ${displayName}.`, "success");
                        },
                    });
                    return;
                }
                const totalEntries = db?.users ? Object.keys(db.users).length : 0;
                ui.modals.confirm({
                    title: `USRBG Banner — ${displayName}`,
                    body: `No USRBG banner found for ${displayName} (${totalEntries} cached entries).`,
                    confirmText: "Refresh Database",
                    onConfirm() {
                        void loadDatabase().then(() => {
                            const refreshed = getBannerUrl(targetId);
                            if (refreshed) {
                                native.copyToClipboard?.(refreshed);
                                native.showToast?.(`USRBG: found banner for ${displayName} and copied URL!`, "success");
                            } else {
                                native.showToast?.(`USRBG: database refreshed — no banner for ${displayName}.`, "info");
                            }
                        });
                    },
                });
            },
        });
        void loadDatabase().then(() => {
            if (!running) return;
            ui.profileSections.update("usrbg-banner", {
                tooltip: `Lookup available · ${Object.keys(db?.users ?? {}).length} database banners`,
            });
        });
    },

    stop() {
        running = false;
        removeProfileSection?.();
        removeProfileSection = null;
    },

    commands: [
        {
            name: "usrbg",
            description: "Look up a user's USRBG banner URL",
            usage: "/usrbg [userId]",
            execute(ctx) {
                const targetId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!targetId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /usrbg <userId>");
                    return { cancel: true };
                }
                const url = getBannerUrl(targetId);
                messages.sendBotMessage(
                    ctx.channelId,
                    url ? `USRBG banner for ${targetId}: ${url}` : `No USRBG banner found for ${targetId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
