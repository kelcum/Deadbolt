import { DeeplLanguages, GoogleLanguages, KagiLanguages, deeplLanguageToGoogleLanguage } from "./languages";
import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, RestAPI, native, ui } = equicord;

const BUTTON_ID = "translate";
const ICON = "icons/Language.svg";

function languageOptions(source: boolean) {
    const provider = settings.store.service;
    const languages = provider === "kagi" ? KagiLanguages : provider === "google" ? GoogleLanguages : DeeplLanguages;
    return Object.entries(languages)
        .filter(([value]) => source || (value !== "auto" && value !== ""))
        .map(([value, label]) => ({ label, value }));
}

function resetLanguageDefaults() {
    const deepL = settings.store.service.startsWith("deepl");
    settings.store.receivedInput = settings.store.sentInput = deepL ? "" : "auto";
    settings.store.receivedOutput = settings.store.sentOutput = deepL ? "en-us" : "en";
}

interface TranslationResult {
    text: string;
    sourceLanguage: string;
}

const MAX_ACCESSORIES = 100;
const translationAccessories = new Map<string, () => void>();
let running = false;
let shownDeeplQuotaToast = false;

async function translateTextWithMeta(text: string, from: string, to: string): Promise<TranslationResult> {
    const service = settings.store.service;
    if (service === "kagi") {
        const token = settings.store.kagiSession.trim();
        if (!token) throw new Error("Kagi session token is not configured.");

        const response = await fetch("https://translate.kagi.com/api/translate", {
            method: "POST",
            headers: { "Content-Type": "application/json", Cookie: `kagi_session=${token}` },
            body: JSON.stringify({ text, from: from || "auto", to, model: "standard" }),
        });
        if (response.status === 401) throw new Error("Invalid or expired Kagi session token.");
        if (!response.ok) throw new Error(`Kagi Translate HTTP ${response.status}`);
        const data = await response.json<{ translation?: string; detected_language?: { label?: string; }; }>();
        if (!data.translation) throw new Error("Kagi did not return a translation.");
        return {
            text: data.translation,
            sourceLanguage: data.detected_language?.label || from || "auto",
        };
    }

    if (service === "deepl" || service === "deepl-pro") {
        const key = settings.store.deeplApiKey.trim();
        if (!key) {
            settings.store.service = "google";
            resetLanguageDefaults();
            native.showToast?.("DeepL API key is not set. Resetting to Google Translate.", "warning");
            return googleTranslateWithMeta(text, deeplLanguageToGoogleLanguage(from), deeplLanguageToGoogleLanguage(to));
        }
        const host = service === "deepl-pro" ? "api.deepl.com" : "api-free.deepl.com";
        const body: Record<string, unknown> = { text: [text], target_lang: (to === "en" ? "en-us" : to === "pt" ? "pt-br" : to).toUpperCase() };
        if (from && from !== "auto") body.source_lang = from.toUpperCase().split("-")[0];
        const res = await fetch(`https://${host}/v2/translate`, {
            method: "POST",
            headers: {
                Authorization: `DeepL-Auth-Key ${key}`,
                "Content-Type": "application/json",
            },
            body: JSON.stringify(body),
        });
        if (res.status === 403) throw new Error("Invalid DeepL API key or version.");
        if (res.status === 456) {
            if (!shownDeeplQuotaToast) {
                shownDeeplQuotaToast = true;
                native.showToast?.("DeepL API quota exceeded. Falling back to Google Translate.", "warning");
            }
            return googleTranslateWithMeta(text, deeplLanguageToGoogleLanguage(from), deeplLanguageToGoogleLanguage(to));
        }
        if (!res.ok) throw new Error(`DeepL HTTP ${res.status}`);
        const data = await res.json();
        const entry = data?.translations?.[0];
        const translated = entry?.text;
        if (typeof translated !== "string") throw new Error("DeepL did not return a translation.");
        const detectedCode = typeof entry?.detected_source_language === "string"
            ? entry.detected_source_language.toLowerCase()
            : from;
        const label = (DeeplLanguages as Record<string, string>)[detectedCode] ?? detectedCode;
        return { text: translated, sourceLanguage: label };
    }

    return googleTranslateWithMeta(text, from, to);
}

async function translateText(text: string, from: string, to: string): Promise<string> {
    return (await translateTextWithMeta(text, from, to)).text;
}

async function googleTranslateWithMeta(text: string, from: string, to: string): Promise<TranslationResult> {
    const sl = from || "auto";
    const tl = to || "en";
    const headers = {
        "User-Agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        Accept: "application/json, text/plain, */*",
    };
    const gtxUrl =
        "https://translate.googleapis.com/translate_a/single?" +
        new URLSearchParams({
            client: "gtx",
            sl,
            tl,
            dt: "t",
            dj: "1",
            source: "input",
            q: text,
        }).toString();
    const res = await fetch(gtxUrl, { headers });
    if (res.ok) {
        const data = await res.json();
        const sentences = Array.isArray(data?.sentences) ? data.sentences : [];
        const translated = sentences.map((s: any) => s?.trans ?? "").join("") || text;
        const srcCode = typeof data?.src === "string" ? data.src : sl;
        const sourceLanguage = (GoogleLanguages as Record<string, string>)[srcCode] ?? srcCode;
        return { text: translated, sourceLanguage };
    }
    if (res.status === 429 || res.status === 403 || res.status >= 500) {
        const fallbackUrl =
            "https://clients5.google.com/translate_a/t?" +
            new URLSearchParams({
                client: "dict-chrome-ex",
                sl,
                tl,
                q: text,
            }).toString();
        const fbRes = await fetch(fallbackUrl, { headers });
        if (fbRes.ok) {
            const fbData = await fbRes.json<any>();
            let translated = text;
            let srcCode = sl;
            if (Array.isArray(fbData)) {
                if (Array.isArray(fbData[0])) {
                    translated = String(fbData[0][0] ?? text);
                    if (typeof fbData[0][1] === "string") srcCode = fbData[0][1];
                } else if (typeof fbData[0] === "string") {
                    translated = fbData[0];
                }
            }
            const sourceLanguage = (GoogleLanguages as Record<string, string>)[srcCode] ?? srcCode;
            return { text: translated, sourceLanguage };
        }
    }
    throw new Error(`Google Translate HTTP ${res.status}`);
}

const settings = definePluginSettings({
    receivedInput: {
        type: OptionType.STRING,
        description: "Language incoming messages are translated from",
        default: "auto",
        hidden: true,
    },
    receivedOutput: {
        type: OptionType.STRING,
        description: "Language incoming messages are translated to",
        default: "en",
        hidden: true,
    },
    sentInput: {
        type: OptionType.STRING,
        description: "Language your messages are translated from",
        default: "auto",
        hidden: true,
    },
    sentOutput: {
        type: OptionType.STRING,
        description: "Language your messages are translated to",
        default: "en",
        hidden: true,
    },
    service: {
        type: OptionType.SELECT,
        description: "Translation provider",
        options: [
            { label: "Google Translate", value: "google", default: true },
            { label: "DeepL Free - API key required", value: "deepl" },
            { label: "DeepL Pro - API key required", value: "deepl-pro" },
            { label: "Kagi Translate - API key required", value: "kagi" },
        ],
        onChange: resetLanguageDefaults,
    },
    deeplApiKey: {
        type: OptionType.STRING,
        description: "Your DeepL API key (from deepl.com/your-account)",
        default: "",
    },
    kagiSession: {
        type: OptionType.STRING,
        description: "Your Kagi session token (from kagi.com/settings?p=user_details)",
        default: "",
    },
    autoTranslate: {
        type: OptionType.BOOLEAN,
        description: "Automatically translate your messages before sending. You can also Shift+click or right-click the translate button to toggle this",
        default: false,
        onChange: refreshButton,
    },
    showAutoTranslateTooltip: {
        type: OptionType.BOOLEAN,
        description: "Show a tooltip on the chat bar button when a message is auto-translated",
        default: true,
    },
    dismissedAutoTranslateAlert: {
        type: OptionType.BOOLEAN,
        default: false,
        hidden: true,
    },
    manageTranslateSettings: {
        type: OptionType.COMPONENT,
        description: "Customize translation languages",
        render: (): Equicord.UiNode => ({
            type: "card",
            gap: 8,
            padding: 10,
            bordered: true,
            children: [
                { type: "heading", title: "Translation Languages", description: "Use /translate <text> or /translate <lang> <text> in chat, or enable Auto-Translate." },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Sent From", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-sent-in", value: settings.store.sentInput, options: languageOptions(true), grow: true, action: "sentInput" },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Sent To", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-sent-out", value: settings.store.sentOutput, options: languageOptions(false), grow: true, action: "sentOutput" },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Received From", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-recv-in", value: settings.store.receivedInput, options: languageOptions(true), grow: true, action: "receivedInput" },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Received To", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-recv-out", value: settings.store.receivedOutput, options: languageOptions(false), grow: true, action: "receivedOutput" },
                    ],
                },
                { type: "divider" },
                {
                    type: "switch",
                    id: "tr-auto",
                    label: "Auto Translate",
                    description: "Automatically translate your messages before sending.",
                    value: settings.store.autoTranslate,
                    action: "autoTranslate",
                },
            ],
        }),
        onAction: (action, value) => {
            if (action === "autoTranslate") {
                setAutoTranslate(value === undefined ? !settings.store.autoTranslate : value === "true");
                return;
            }
            if (value === undefined) return;
            if (action === "sentInput") settings.store.sentInput = value;
            else if (action === "sentOutput") settings.store.sentOutput = value;
            else if (action === "receivedInput") settings.store.receivedInput = value;
            else if (action === "receivedOutput") settings.store.receivedOutput = value;
        },
    },
});

const removeSlots: (() => void)[] = [];
let tooltipTimer: number | undefined;

function buttonState() {
    const active = settings.store.autoTranslate;
    return { icon: ICON, active, color: active ? "brand" : "default", tooltip: "Open Translate" };
}

function refreshButton() {
    ui.chatButtons.update(BUTTON_ID, buttonState());
}

function setAutoTranslate(active: boolean) {
    settings.store.autoTranslate = active;
    refreshButton();
    if (active && !settings.store.dismissedAutoTranslateAlert) {
        settings.store.dismissedAutoTranslateAlert = true;
        ui.modals.alert("Auto-Translate Enabled", "Your messages will be translated by the selected provider before sending.");
    }
}

function showTranslationError(error: unknown) {
    native.showToast?.(`Translate failed: ${error instanceof Error ? error.message : String(error)}`, "danger");
}

async function translateMessage(event: Equicord.UiClickEvent) {
    const { channelId, messageId } = event;
    if (!channelId || !messageId) return;
    try {
        const message = await getContextMessage(event);
        if (!message) {
            native.showToast?.("Could not load that message.", "danger");
            return;
        }
        const text = message.content || message.message_snapshots?.[0]?.message?.content
            || message.embeds?.find((embed: { type: string }) => embed.type === "auto_moderation_message")?.description;
        if (!text?.trim()) {
            native.showToast?.("This message has no text to translate.", "info");
            return;
        }
        const result = await translateTextWithMeta(text, settings.store.receivedInput, settings.store.receivedOutput);
        if (!running) return;
        const existing = translationAccessories.get(messageId);
        if (existing) {
            existing();
            translationAccessories.delete(messageId);
        }
        if (translationAccessories.size >= MAX_ACCESSORIES) {
            const oldest = translationAccessories.keys().next().value;
            if (oldest !== undefined) {
                translationAccessories.get(oldest)?.();
                translationAccessories.delete(oldest);
            }
        }
        const dispose = ui.messageAccessories.add(
            `translation-${messageId}`,
            {
                icon: ICON,
                label: `Translated from ${result.sourceLanguage}`,
                text: result.text,
                tooltip: "Click to dismiss translation",
                onClick() {
                    dispose();
                    translationAccessories.delete(messageId);
                },
            },
            messageId,
        );
        translationAccessories.set(messageId, dispose);
        ui.modals.alert(`Translation (from ${result.sourceLanguage})`, result.text);
    } catch (error) {
        showTranslationError(error);
    }
}

async function translateAndSend(channelId: string, text: string, message: Equicord.OutgoingMessage, target: string, fallback: boolean) {
    let content: string;
    try {
        content = await translateText(text, settings.store.sentInput, target);
    } catch (error) {
        showTranslationError(error);
        if (!fallback) return;
        content = text;
    }
    await RestAPI.post({
        url: `/channels/${channelId}/messages`,
        body: { content, flags: message.flags ?? 0, ...(message.nonce ? { nonce: message.nonce } : {}) },
    });
}

definePlugin({
    name: "Translate",
    description: "Translate messages with Google Translate, DeepL or Kagi.",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "AshtonMemer", id: "373657230530052099" },
        { name: "koish1", id: "291089948709486593" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        running = true;
        shownDeeplQuotaToast = false;
        removeSlots.push(
            ui.chatButtons.add(BUTTON_ID, {
                ...buttonState(),
                onClick() {
                    const active = settings.store.autoTranslate;
                    const from = languageOptions(true).find(option => option.value === settings.store.sentInput)?.label ?? settings.store.sentInput;
                    const to = languageOptions(false).find(option => option.value === settings.store.sentOutput)?.label ?? settings.store.sentOutput;
                    ui.modals.confirm({
                        title: "Translate",
                        body: `Outgoing messages: ${from} → ${to}. Choose languages under Translate in plugin settings.`,
                        confirmText: active ? "Disable Auto-Translate" : "Enable Auto-Translate",
                        onConfirm: () => setAutoTranslate(!active),
                    });
                },
            }),
            ui.messagePopover.add(BUTTON_ID, { icon: ICON, label: "Translate", tooltip: "Translate", onClick: translateMessage }),
            ui.contextMenus.add("message", { id: BUTTON_ID, icon: ICON, label: "Translate", onClick: translateMessage }),
        );
    },

    stop() {
        running = false;
        shownDeeplQuotaToast = false;
        clearTimeout(tooltipTimer);
        tooltipTimer = undefined;
        removeSlots.splice(0).forEach(remove => remove());
        for (const dispose of translationAccessories.values()) {
            dispose();
        }
        translationAccessories.clear();
    },

    gateway: {
        MESSAGE_DELETE(data: Record<string, any>) {
            const id = typeof data?.id === "string" ? data.id : "";
            if (!id) return;
            const dispose = translationAccessories.get(id);
            if (dispose) {
                dispose();
                translationAccessories.delete(id);
            }
        },
        MESSAGE_DELETE_BULK(data: Record<string, any>) {
            if (!Array.isArray(data?.ids)) return;
            for (const id of data.ids) {
                const key = String(id);
                const dispose = translationAccessories.get(key);
                if (dispose) {
                    dispose();
                    translationAccessories.delete(key);
                }
            }
        },
    },

    commands: [{
        name: "translate",
        description: "Translate text into the configured outgoing language and send it",
        usage: "/translate [language] <text>",
        execute(ctx) {
            if (!ctx.rawArgs) return { reply: "Usage: /translate [language] <text>" };
            const explicit = ctx.args.length > 1 ? languageOptions(false).find(option => option.value === ctx.args[0]) : undefined;
            const text = explicit ? ctx.rawArgs.slice(explicit.value.length).trimStart() : ctx.rawArgs;
            void translateAndSend(ctx.channelId, text, ctx.message, explicit?.value ?? settings.store.sentOutput, false)
                .catch(showTranslationError);
            return { cancel: true };
        },
    }],

    onBeforeMessageSend(channelId, message) {
        if (!settings.store.autoTranslate || !message.content.trim() || message.content.startsWith("/")) return;
        if (settings.store.showAutoTranslateTooltip) {
            ui.chatButtons.update(BUTTON_ID, { tooltip: "Auto-Translate Enabled" });
            clearTimeout(tooltipTimer);
            tooltipTimer = setTimeout(refreshButton, 2000);
        }
        void translateAndSend(channelId, message.content, message, settings.store.sentOutput, true).catch(showTranslationError);
        return { cancel: true };
    },
});
