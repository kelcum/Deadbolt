import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native, commands } = equicord;

const DefaultEngines: Record<string, string> = {
    Google: "https://www.google.com/search?q=",
    DuckDuckGo: "https://duckduckgo.com/?q=",
    Brave: "https://search.brave.com/search?q=",
    Bing: "https://www.bing.com/search?q=",
    Yahoo: "https://search.yahoo.com/search?p=",
    Yandex: "https://yandex.com/search/?text=",
    GitHub: "https://github.com/search?q=",
    Reddit: "https://www.reddit.com/search?q=",
    Wikipedia: "https://wikipedia.org/w/index.php?search=",
    Startpage: "https://www.startpage.com/sp/search?query=",
    Kagi: "https://kagi.com/search?q=",
};

function resolveActiveEngine(): { name: string; url: string; } {
    const customName = settings.store.customEngineName.trim();
    const customUrl = settings.store.customEngineURL.trim();
    const choice = settings.store.replacementEngine;

    const hasCustom = Boolean(customName && customUrl);
    if (choice === "custom" && hasCustom) {
        return { name: customName, url: customUrl };
    }
    if (choice === "custom" && customUrl) {
        return { name: "Custom Engine", url: customUrl };
    }
    if (choice !== "off" && DefaultEngines[choice]) {
        return { name: choice, url: DefaultEngines[choice] };
    }
    return { name: "Google", url: DefaultEngines.Google };
}

function isValidHttpUrl(raw: string): boolean {
    try {
        const parsed = new URL(raw);
        return parsed.protocol === "https:" || parsed.protocol === "http:";
    } catch {
        return false;
    }
}

function menuLabel(): string {
    const choice = settings.store.replacementEngine;
    if (choice === "off") return "Search Text";
    if (choice === "custom") {
        const customUrl = settings.store.customEngineURL.trim();
        if (!customUrl) return "Search Text";
        return `Search with ${settings.store.customEngineName.trim() || "Custom Engine"}`;
    }
    if (DefaultEngines[choice]) {
        return `Search with ${choice}`;
    }
    return "Search Text";
}

let removeMenu: (() => void) | null = null;
let running = false;

function updateMenuLabel() {
    if (!running) return;
    ui.contextMenus.update("message", "vc-search-text", {
        label: menuLabel(),
    });
}

function runSearch(query: string, engineUrl?: string) {
    const trimmed = query.trim();
    if (!trimmed) return;
    const base = (engineUrl ?? resolveActiveEngine().url).trim();
    const targetUrl = `${base}${encodeURIComponent(trimmed)}`;
    if (!isValidHttpUrl(targetUrl)) {
        native.showToast?.("ReplaceGoogleSearch: search engine URL must use https:// or http://.", "danger");
        return;
    }
    try {
        native.openExternal?.(targetUrl);
    } catch {
        native.showToast?.("ReplaceGoogleSearch: failed to open external browser.", "danger");
    }
}

const settings = definePluginSettings({
    customEngineName: {
        description: "Name of the custom search engine",
        type: OptionType.STRING,
        default: "",
        onChange: updateMenuLabel,
    },
    customEngineURL: {
        description: "The URL of your Engine",
        type: OptionType.STRING,
        default: "",
        onChange: updateMenuLabel,
    },
    replacementEngine: {
        description: "Replace with a specific search engine instead of adding a menu",
        type: OptionType.SELECT,
        options: [
            { label: "Off", value: "off", default: true },
            { label: "Custom Engine", value: "custom" },
            ...Object.keys(DefaultEngines).map(engine => ({ label: engine, value: engine })),
        ],
        onChange: updateMenuLabel,
    },
});

definePlugin({
    name: "ReplaceGoogleSearch",
    description: "Replaces the Google search with different Engine(s)",
    authors: [
        { name: "Moxxie", id: "712653921692155965" },
        { name: "Ethan", id: "721717126523781240" },
    ],
    tags: ["Utility", "Customisation"],
    settings,

    start() {
        running = true;
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-search-text",
            label: menuLabel(),
            icon: "icons/MagnifyingGlass.svg",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const text = (typeof msg?.content === "string" && msg.content.trim())
                    || native.readClipboard?.()?.trim()
                    || "";
                if (!text) {
                    native.showToast?.("ReplaceGoogleSearch: Message has no text to search.", "warning");
                    return;
                }
                const engine = resolveActiveEngine();
                runSearch(text, engine.url);
            },
        });
    },

    stop() {
        running = false;
        removeMenu?.();
        removeMenu = null;
    },

    onBeforeMessageSend(channelId, message) {
        const raw = typeof message.content === "string" ? message.content.trim() : "";
        if (!/^\/search(?:\s|$)/i.test(raw)) return;
        if (commands.list().some(c => c.name === "search")) return;
        try {
            const query = raw.slice("/search".length).trim();
            if (!query) {
                const active = resolveActiveEngine();
                messages.sendBotMessage(channelId, `Usage: /websearch <query> (active engine: ${active.name})`);
                return { cancel: true };
            }
            runSearch(query);
        } catch {
            native.showToast?.("ReplaceGoogleSearch: failed to run search.", "danger");
        }
        return { cancel: true };
    },

    commands: [
        {
            name: "websearch",
            description: "Search the web with your configured search engine",
            usage: "/websearch <query>",
            execute(ctx) {
                const query = ctx.rawArgs.trim();
                if (!query) {
                    const active = resolveActiveEngine();
                    messages.sendBotMessage(ctx.channelId, `Usage: /websearch <query> (active engine: ${active.name})`);
                    return { cancel: true };
                }
                runSearch(query);
                return { cancel: true };
            },
        },
    ],
});
