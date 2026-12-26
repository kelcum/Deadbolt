import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    targetLanguage: {
        type: OptionType.STRING,
        description: "Target language code for translations (e.g. en, es, fr, de, ja).",
        default: "en",
        onChange: resetTranslations,
    },
    excludedLanguages: {
        type: OptionType.STRING,
        description: "Language codes to exclude from translation (e.g. en, es, fr, de, ja).",
        default: "en",
        onChange: resetTranslations,
    },
    confidenceRequirement: {
        type: OptionType.SLIDER,
        description: "Minimum confidence (0 to 1) required to show a translation.",
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
        default: 0.8,
        onChange: resetTranslations,
    },
    autoTranslate: {
        onChange: resetTranslations,
        type: OptionType.BOOLEAN,
        description: "Automatically translate messages as they appear.",
        default: true,
    },
    skipOwnMessages: {
        onChange: resetTranslations,
        type: OptionType.BOOLEAN,
        description: "Do not translate your own messages.",
        default: true,
    },
    skipBotMessages: {
        onChange: resetTranslations,
        type: OptionType.BOOLEAN,
        description: "Do not translate bot messages.",
        default: false,
    },
    ignoredGuilds: {
        onChange: resetTranslations,
        type: OptionType.STRING,
        description: "Comma-separated list of server IDs to not translate in.",
        default: "",
    },
    ignoredChannels: {
        onChange: resetTranslations,
        type: OptionType.STRING,
        description: "Comma-separated list of channel IDs to not translate in.",
        default: "",
    },
    ignoredUsers: {
        onChange: resetTranslations,
        type: OptionType.STRING,
        description: "Comma-separated list of user IDs to not translate.",
        default: "",
    },
    showIndicator: {
        type: OptionType.BOOLEAN,
        description: "Append a small (translated) indicator to translated messages.",
        default: true,
        onChange: refreshTranslations,
    },
    showOriginal: {
        type: OptionType.SELECT,
        description: "Show the original and translated text.",
        options: [
            { label: "Don't show original.", value: "no-orig", default: true },
            { label: "Show original in subtext", value: "orig-in-subtext" },
            { label: "Show original message, translation in subtext", value: "trans-in-subtext" },
        ],
        onChange: refreshTranslations,
    },
});

interface TranslateResponse {
    src?: string;
    confidence?: number;
    sentences?: { trans?: string; }[];
}

interface CachedTranslation {
    channelId: string;
    original: string;
    translated: string;
    sourceLang: string;
    replaced: boolean;
}

const MAX_CACHE = 200;
const MAX_REPLACEMENTS = 32;

const messageCache = new Map<string, CachedTranslation>();
const inProgress = new Map<string, { text: string; }>();
const failed = new Map<string, string>();
let running = false;

function display(messageId: string, entry: CachedTranslation, replace: boolean) {
    if (entry.replaced === replace) return;
    if (replace && [...messageCache.values()].filter(item => item.replaced).length >= MAX_REPLACEMENTS) return;
    const text = replace ? entry.translated : entry.original;
    if (updateMessage(entry.channelId, messageId, { __equicordDisplayContent: { original: entry.original, text } })) {
        entry.replaced = replace;
    }
}

function refreshTranslations() {
    if (!running) return;
    for (const [id, entry] of messageCache) display(id, entry, settings.store.showOriginal !== "trans-in-subtext");
    refreshMessageAccessories();
}

function resetTranslations() {
    inProgress.clear();
    failed.clear();
    for (const [id, entry] of messageCache) display(id, entry, false);
    messageCache.clear();
    if (running) refreshMessageAccessories();
}

function forgetTranslation(id: string) {
    inProgress.delete(id);
    messageCache.delete(id);
    failed.delete(id);
}

function parseList(value: string): Set<string> {
    return new Set(
        String(value ?? "")
            .split(",")
            .map(s => s.trim().toLowerCase())
            .filter(Boolean),
    );
}

function getExcludedLanguages(): Set<string> {
    return parseList(settings.store.excludedLanguages);
}

function getIgnoredGuilds(): Set<string> {
    return parseList(settings.store.ignoredGuilds);
}

function getIgnoredChannels(): Set<string> {
    return parseList(settings.store.ignoredChannels);
}

function getIgnoredUsers(): Set<string> {
    return parseList(settings.store.ignoredUsers);
}

function shouldAutoTranslate(msg: Record<string, any>): boolean {
    if (msg?.deleted || !msg?.id || !msg?.content || typeof msg.content !== "string") return false;
    const text = msg.content.trim();
    if (!text) return false;
    const messageId = String(msg.id);
    if (failed.get(messageId) === text) return false;

    if (!settings.store.autoTranslate) return false;
    const channelId = msg.channel_id ? String(msg.channel_id) : undefined;

    if (settings.store.skipOwnMessages) {
        const meId = UserStore.getCurrentUser()?.id;
        if (meId && String(msg.author?.id ?? "") === String(meId)) return false;
    }

    if (settings.store.skipBotMessages && msg.author?.bot) return false;

    if (msg.author?.id && getIgnoredUsers().has(String(msg.author.id).toLowerCase())) return false;
    if (channelId && getIgnoredChannels().has(channelId.toLowerCase())) return false;

    const guildId = msg.guild_id ?? (channelId ? ChannelStore.getChannel(channelId)?.guild_id : undefined);
    if (guildId && getIgnoredGuilds().has(String(guildId).toLowerCase())) return false;

    return true;
}

async function fetchTranslation(text: string, targetLang: string): Promise<TranslateResponse> {
    const query = new URLSearchParams({
        client: "gtx",
        sl: "auto",
        tl: targetLang,
        dt: "t",
        dj: "1",
        q: text,
    });
    const response = await fetch(`https://translate.googleapis.com/translate_a/single?${query}`);
    if (!response.ok) throw new Error(`Translation HTTP ${response.status}`);
    return await response.json<TranslateResponse>();
}

async function autoTranslateMessage(msg: Record<string, any>): Promise<void> {
    const messageId = String(msg.id);
    const text = String(msg.content).trim();

    if (inProgress.get(messageId)?.text === msg.content) return;

    const request = { text: String(msg.content) };
    inProgress.set(messageId, request);
    try {
        const targetLang = settings.store.targetLanguage.trim().toLowerCase() || "en";
        const data = await fetchTranslation(text, targetLang);
        if (!running || inProgress.get(messageId) !== request) return;
        const sourceLang = String(data.src ?? "").trim().toLowerCase();
        const confidence = typeof data.confidence === "number" ? data.confidence : 1;

        if (
            !sourceLang ||
            sourceLang === targetLang ||
            confidence < settings.store.confidenceRequirement ||
            getExcludedLanguages().has(sourceLang)
        ) {
            failed.set(messageId, text);
            return;
        }

        const translatedText = data.sentences?.map(s => s.trans ?? "").filter(Boolean).join("") ?? "";
        if (!translatedText || translatedText === text) {
            failed.set(messageId, text);
            return;
        }

        const entry: CachedTranslation = {
            channelId: String(msg.channel_id),
            original: request.text,
            replaced: false,
            translated: translatedText,
            sourceLang: data.src || sourceLang,
        };
        messageCache.set(messageId, entry);
        if (messageCache.size > MAX_CACHE) {
            const oldest = messageCache.keys().next().value;
            if (oldest !== undefined) {
                display(oldest, messageCache.get(oldest)!, false);
                messageCache.delete(oldest);
            }
        }
        refreshMessageAccessories(messageId);
    } catch {
        if (inProgress.get(messageId) === request) failed.set(messageId, text);
    } finally {
        if (inProgress.get(messageId) === request) inProgress.delete(messageId);
        if (failed.size > MAX_CACHE) {
            const oldest = failed.keys().next().value;
            if (oldest !== undefined) failed.delete(oldest);
        }
    }
}

definePlugin({
    name: "MessageTranslate",
    description: "Auto translate messages to your language with caching, per-channel toggles, and more options.",
    tags: ["Chat", "Utility"],
    authors: [Devs.creations],
    settings,

    start() {
        running = true;
        addMessageAccessory("MessageTranslate", ({ message }) => {
            const cached = messageCache.get(message.id);
            if (!shouldAutoTranslate(message)) {
                if (cached) display(message.id, cached, false);
                return null;
            }
            if (!cached || cached.original !== message.content) {
                messageCache.delete(message.id);
                void autoTranslateMessage(message);
                return null;
            }
            const mode = settings.store.showOriginal;
            display(message.id, cached, mode !== "trans-in-subtext");
            const nodes: Equicord.UiNode[] = [];
            const text = (cached.replaced ? cached.original : cached.translated).replace(/\|\|[\s\S]*?(?:\|\||$)/g, "[spoiler]");
            if (mode === "trans-in-subtext" || (mode === "orig-in-subtext" && cached.replaced)) {
                nodes.push({
                    type: "row", gap: 4, align: "center",
                    children: [
                        { type: "icon", icon: "icons/Language.svg", size: 16, color: "muted" },
                        { type: "text", text, size: 13, color: "muted" },
                    ],
                });
            } else if (!cached.replaced) {
                nodes.push({ type: "text", text });
            }
            if (settings.store.showIndicator) nodes.push({ type: "text", text: `translated from ${cached.sourceLang}`, size: 11, color: "muted" });
            return nodes.length ? nodes : null;
        });
    },

    gateway: {
        READY: resetTranslations,
        MESSAGE_UPDATE(data) {
            if (typeof data.content === "string") forgetTranslation(data.id);
        },
        MESSAGE_DELETE(data) {
            forgetTranslation(data.id);
        },
        MESSAGE_DELETE_BULK(data) {
            if (Array.isArray(data.ids)) for (const id of data.ids) forgetTranslation(id);
        },
    },

    stop() {
        running = false;
        removeMessageAccessory("MessageTranslate");
        resetTranslations();
    },
});
