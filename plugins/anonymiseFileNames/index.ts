const { OptionType, definePlugin, definePluginSettings, native, messages, ui } = equicord;

const tarExtMatcher = /\.tar\.\w+$/;
const BUTTON_ID = "anonymise-file-names";
const CACHE_TTL_MS = 60_000;

interface CachedRename {
    anonymised: string;
    at: number;
}

const recentRenames = new Map<string, CachedRename[]>();
const recentAnonymised = new Map<string, number[]>();
let removeBtn: (() => void) | null = null;

function pruneCaches(now: number): void {
    for (const [k, list] of recentRenames) {
        const kept = list.filter(v => now - v.at <= CACHE_TTL_MS);
        if (kept.length) recentRenames.set(k, kept);
        else recentRenames.delete(k);
    }
    for (const [k, list] of recentAnonymised) {
        const kept = list.filter(at => now - at <= CACHE_TTL_MS);
        if (kept.length) recentAnonymised.set(k, kept);
        else recentAnonymised.delete(k);
    }
}

function pushMapQueue<T>(map: Map<string, T[]>, key: string, item: T): void {
    const existing = map.get(key);
    if (existing) existing.push(item);
    else map.set(key, [item]);
}

function shiftMapQueue<T>(map: Map<string, T[]>, key: string): T | undefined {
    const existing = map.get(key);
    if (!existing || existing.length === 0) return undefined;
    const item = existing.shift();
    if (existing.length === 0) map.delete(key);
    return item;
}

function syncButton(): void {
    const enabled = settings.store.anonymiseByDefault;
    ui.chatButtons.update(BUTTON_ID, {
        icon: enabled ? "icons/EyeSlash.svg" : "icons/Eye.svg",
        tooltip: enabled ? "Using anonymous file name" : "Using normal file name",
        active: enabled,
        color: enabled ? "brand" : "muted",
    });
}

const settings = definePluginSettings({
    anonymiseByDefault: {
        description: "Whether to anonymise file names by default",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: syncButton,
    },
    spoilerMessages: {
        description: "Spoiler messages",
        type: OptionType.BOOLEAN,
        default: false,
    },
    method: {
        description: "Anonymising method",
        type: OptionType.SELECT,
        options: [
            { label: "Random Characters", value: 0, default: true },
            { label: "Consistent", value: 1 },
            { label: "Timestamp", value: 2 },
            { label: "Date", value: 3 },
        ],
    },
    randomisedLength: {
        description: "Random characters length",
        type: OptionType.NUMBER,
        default: 7,
    },
    consistent: {
        description: "Consistent filename",
        type: OptionType.STRING,
        default: "image",
    },
    dateFormat: {
        description: "Date format (YYYY, MM, DD, HH, mm, ss, SSS are supported)",
        type: OptionType.STRING,
        default: "YYYY-MM-DD_HH-mm-ss-SSS",
    },
});

function anonymiseName(originalFileName: string): string {
    const hadSpoiler = originalFileName.startsWith("SPOILER_");
    const cleanName = hadSpoiler ? originalFileName.slice("SPOILER_".length) : originalFileName;
    const tarMatch = tarExtMatcher.exec(cleanName);
    const extIdx = tarMatch?.index ?? cleanName.lastIndexOf(".");
    const ext = extIdx !== -1 ? cleanName.slice(extIdx) : "";
    const addSpoiler = (s: string) =>
        (settings.store.spoilerMessages || hadSpoiler) && !s.startsWith("SPOILER_") ? `SPOILER_${s}` : s;

    if (!settings.store.anonymiseByDefault) {
        return addSpoiler(cleanName);
    }

    switch (settings.store.method) {
        case 0: {
            const chars = "0123456789bdfhjkmnpqrstvwxz";
            const len = Math.max(1, Math.floor(Number(settings.store.randomisedLength) || 7));
            let out = "";
            for (let i = 0; i < len; i++) out += chars[Math.floor(Math.random() * chars.length)];
            return addSpoiler(out + ext);
        }
        case 1:
            return addSpoiler((settings.store.consistent || "image") + ext);
        case 2:
            return addSpoiler(Date.now().toString() + ext);
        case 3: {
            const now = new Date();
            const rawFmt = typeof settings.store.dateFormat === "string"
                ? settings.store.dateFormat
                : "YYYY-MM-DD_HH-mm-ss-SSS";
            const fmt = rawFmt
                .replace(/YYYY/g, now.getFullYear().toString())
                .replace(/MM/g, (now.getMonth() + 1).toString().padStart(2, "0"))
                .replace(/DD/g, now.getDate().toString().padStart(2, "0"))
                .replace(/HH/g, now.getHours().toString().padStart(2, "0"))
                .replace(/mm/g, now.getMinutes().toString().padStart(2, "0"))
                .replace(/ss/g, now.getSeconds().toString().padStart(2, "0"))
                .replace(/SSS/g, now.getMilliseconds().toString().padStart(3, "0"));
            return addSpoiler((fmt || Date.now().toString()) + ext);
        }
        default:
            return addSpoiler(originalFileName);
    }
}

definePlugin({
    name: "AnonymiseFileNames",
    description: "Anonymise uploaded file names",
    authors: [{ name: "fawn", id: "336678828233588736" }],
    tags: ["Privacy", "Utility"],
    settings,

    start() {
        const enabled = settings.store.anonymiseByDefault;
        removeBtn = ui.chatButtons.add(BUTTON_ID, {
            icon: enabled ? "icons/EyeSlash.svg" : "icons/Eye.svg",
            tooltip: enabled ? "Using anonymous file name" : "Using normal file name",
            label: "Anonymise File Names",
            active: enabled,
            color: enabled ? "brand" : "muted",
            onClick() {
                settings.store.anonymiseByDefault = !settings.store.anonymiseByDefault;
                syncButton();
                native.showToast?.(
                    settings.store.anonymiseByDefault ? "Using anonymous file names" : "Using normal file names",
                    "info",
                );
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        recentRenames.clear();
        recentAnonymised.clear();
    },

    commands: [
        {
            name: "anonspoiler",
            description: "Toggle your spoiler",
            usage: "/anonspoiler [true|false]",
            execute(ctx) {
                const raw = ctx.args[0]?.toLowerCase();
                if (raw === "true" || raw === "on" || raw === "1") {
                    settings.store.spoilerMessages = true;
                } else if (raw === "false" || raw === "off" || raw === "0") {
                    settings.store.spoilerMessages = false;
                } else {
                    settings.store.spoilerMessages = !settings.store.spoilerMessages;
                }
                const text = settings.store.spoilerMessages ? "Spoiler enabled!" : "Spoiler disabled!";
                messages.sendBotMessage(ctx.channelId, text);
                return { cancel: true };
            },
        },
    ],

    onBeforeRestRequest(req) {
        if ((req.method !== "POST" && req.method !== "PATCH") || !req.body || typeof req.body !== "object") return;
        const now = Date.now();
        pruneCaches(now);

        const attachMatch = req.url.match(/^\/channels\/(\d+)\/attachments(?:\?|$)/);
        if (req.method === "POST" && attachMatch && Array.isArray(req.body.files)) {
            const channelId = attachMatch[1];
            for (const f of req.body.files) {
                if (f && typeof f.filename === "string") {
                    const orig = f.filename;
                    const renamed = anonymiseName(orig);
                    if (renamed !== orig) {
                        f.filename = renamed;
                        pushMapQueue(recentRenames, `${channelId}:${orig}`, { anonymised: renamed, at: now });
                        pushMapQueue(recentAnonymised, `${channelId}:${renamed}`, now);
                    }
                }
            }
            return;
        }

        const msgMatch = req.url.match(/^\/channels\/(\d+)\/messages(?:\/\d+)?(?:\?|$)/);
        if (msgMatch && Array.isArray(req.body.attachments)) {
            const channelId = msgMatch[1];
            for (const att of req.body.attachments) {
                if (att && typeof att.filename === "string") {
                    const alreadyKey = `${channelId}:${att.filename}`;
                    if (shiftMapQueue(recentAnonymised, alreadyKey) !== undefined) {
                        continue;
                    }
                    const cached = shiftMapQueue(recentRenames, alreadyKey);
                    if (cached) {
                        att.filename = cached.anonymised;
                        continue;
                    }
                    const renamed = anonymiseName(att.filename);
                    if (renamed !== att.filename) {
                        att.filename = renamed;
                    }
                }
            }
        }
    },
});
