const { OptionType, definePlugin, definePluginSettings, styles, storage, messages, ui, native } = equicord;

const ACTIVE_STYLE_ID = "quick-theme-switcher-active";
const ONLINE_LINKS_KEY = "onlineThemeLinks";
const RECENT_ORDER_KEY = "recentThemeOrder";

interface ThemeItem {
    name: string;
    id: string;
    type: "local" | "online";
}

let themeList: ThemeItem[] = [];
let currentIndex = -1;
let activeThemeId: string | null = null;
let removeActiveStyle: (() => void) | undefined;
let removeHeaderBtn: (() => void) | undefined;
let fileWatcher: number | null = null;
let lastThemeCount = 0;
let running = false;
let applySeq = 0;

function getOnlineLinks(): string[] {
    const raw = storage.get<unknown>(ONLINE_LINKS_KEY, []);
    return Array.isArray(raw) ? raw.filter((v): v is string => typeof v === "string" && v.trim().length > 0) : [];
}

function getRecentOrder(): Record<string, number> {
    const raw = storage.get<unknown>(RECENT_ORDER_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, number>) : {};
}

function recordThemeRecent(id: string): void {
    const recent = { ...getRecentOrder(), [id]: Date.now() };
    storage.set(RECENT_ORDER_KEY, recent);
}

function getAllThemes(): ThemeItem[] {
    const themes: ThemeItem[] = [];
    if (settings.store.includeLocal) {
        const localThemes = styles.listThemes();
        for (const fileName of localThemes) {
            if (!fileName.endsWith(".css") || fileName === "source.theme.css") continue;
            themes.push({
                name: fileName.replace(/\.css$/, ""),
                id: fileName,
                type: "local",
            });
        }
    }

    if (settings.store.includeOnline) {
        for (const link of getOnlineLinks()) {
            const cleanLink = link.replace(/^@(?:light|dark)\s+/, "");
            const name = cleanLink.split("/").pop()?.replace(/\.css$/, "") || cleanLink;
            themes.push({
                name,
                id: link,
                type: "online",
            });
        }
    }

    const { sortOrder } = settings.store;
    if (sortOrder === "alphabetical") {
        themes.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
    } else if (sortOrder === "reverse") {
        themes.sort((a, b) => b.name.localeCompare(a.name, undefined, { sensitivity: "base" }));
    } else if (sortOrder === "recent") {
        const recent = getRecentOrder();
        themes.sort((a, b) => (recent[b.id] ?? 0) - (recent[a.id] ?? 0));
    }

    return themes;
}

function updateHeaderButton(): void {
    if (!running) return;
    const active = Boolean(activeThemeId);
    const activeItem = themeList.find(t => t.id === activeThemeId);
    const activeName = activeItem?.name ?? activeThemeId?.replace(/\.css$/, "") ?? "";
    const meta = {
        icon: "icons/PaintPalette.svg",
        tooltip: active ? `Quick Theme: ${activeName} (click for next)` : "Quick Theme Switcher (click to cycle)",
        active,
        color: (active ? "brand" : "default") as "brand" | "default",
    };
    if (removeHeaderBtn) {
        ui.headerBar.update("quick-theme-switcher", meta);
    } else {
        removeHeaderBtn = ui.headerBar.add("quick-theme-switcher", {
            ...meta,
            onClick: () => {
                const switched = switchTheme("next");
                if (!switched && !themeList.length) {
                    native.showToast?.("QuickThemeSwitcher: no themes found.", "info");
                }
            },
        });
    }
}

function clearActiveStyle(): void {
    removeActiveStyle?.();
    removeActiveStyle = undefined;
    activeThemeId = null;
}

function applyTheme(theme: ThemeItem | null): boolean {
    const seq = ++applySeq;
    clearActiveStyle();
    if (!theme) {
        updateHeaderButton();
        return true;
    }

    if (theme.type === "local") {
        let css = "";
        try {
            css = styles.readTheme(theme.id);
        } catch {
            updateHeaderButton();
            native.showToast?.(`QuickThemeSwitcher: failed to read "${theme.name}".`, "danger");
            return false;
        }
        if (!css) {
            updateHeaderButton();
            native.showToast?.(`QuickThemeSwitcher: theme "${theme.name}" is empty or unreadable.`, "warning");
            return false;
        }
        removeActiveStyle = styles.register(ACTIVE_STYLE_ID, css);
        activeThemeId = theme.id;
        recordThemeRecent(theme.id);
        updateHeaderButton();
        return true;
    }

    const cleanUrl = theme.id.replace(/^@(?:light|dark)\s+/, "");
    if (!cleanUrl.startsWith("https://")) {
        native.showToast?.(`QuickThemeSwitcher: online theme must use https://`, "warning");
        updateHeaderButton();
        return false;
    }

    activeThemeId = theme.id;
    recordThemeRecent(theme.id);
    updateHeaderButton();
    void fetch(cleanUrl)
        .then(res => (res.ok ? res.text() : ""))
        .then(css => {
            if (!running || seq !== applySeq) return;
            if (!css) {
                clearActiveStyle();
                updateHeaderButton();
                native.showToast?.(`QuickThemeSwitcher: failed to load "${theme.name}".`, "danger");
                return;
            }
            removeActiveStyle?.();
            removeActiveStyle = styles.register(ACTIVE_STYLE_ID, css);
            activeThemeId = theme.id;
            updateHeaderButton();
        })
        .catch(() => {
            if (!running || seq !== applySeq) return;
            clearActiveStyle();
            updateHeaderButton();
            native.showToast?.(`QuickThemeSwitcher: failed to load "${theme.name}".`, "danger");
        });
    return true;
}

function refreshThemeList(silent = false): void {
    const oldTheme = activeThemeId;
    const oldCount = themeList.length;
    themeList = getAllThemes();
    if (oldTheme) {
        const idx = themeList.findIndex(t => t.id === oldTheme);
        currentIndex = idx;
    } else if (currentIndex >= themeList.length) {
        currentIndex = themeList.length ? 0 : -1;
    }

    if (!silent && settings.store.showNotifications && themeList.length !== oldCount) {
        const diff = themeList.length - oldCount;
        const action = diff > 0 ? "Added" : "Removed";
        const count = Math.abs(diff);
        native.showToast?.(`${action} ${count} theme${count > 1 ? "s" : ""}`, "success");
    }
    lastThemeCount = themeList.filter(t => t.type === "local").length;
}

function switchTheme(direction: "next" | "prev"): ThemeItem | null {
    if (!themeList.length) refreshThemeList(true);
    if (!themeList.length) return null;

    if (currentIndex < 0) {
        currentIndex = direction === "next" ? 0 : themeList.length - 1;
    } else {
        currentIndex =
            direction === "next"
                ? (currentIndex + 1) % themeList.length
                : (currentIndex - 1 + themeList.length) % themeList.length;
    }
    const target = themeList[currentIndex];
    if (!applyTheme(target)) return null;
    native.showToast?.(`Switched theme: ${target.name}`, "success");
    return target;
}

function restartWatcher(): void {
    if (fileWatcher !== null) {
        clearInterval(fileWatcher);
        fileWatcher = null;
    }
    if (!running) return;
    if (settings.store.autoRefresh && settings.store.includeLocal) {
        fileWatcher = setInterval(() => {
            const currentCount = styles
                .listThemes()
                .filter(f => f.endsWith(".css") && f !== "source.theme.css").length;
            if (lastThemeCount && currentCount !== lastThemeCount) {
                refreshThemeList(false);
            }
            lastThemeCount = currentCount;
        }, 2000);
    }
}

const settings = definePluginSettings({
    includeLocal: {
        type: OptionType.BOOLEAN,
        description: "Include local themes",
        default: true,
        onChange: () => {
            if (!running) return;
            refreshThemeList(true);
            restartWatcher();
        },
    },
    includeOnline: {
        type: OptionType.BOOLEAN,
        description: "Include online themes",
        default: true,
        onChange: () => {
            if (!running) return;
            refreshThemeList(true);
        },
    },
    sortOrder: {
        type: OptionType.SELECT,
        description: "Sort method",
        options: [
            { label: "A-Z", value: "alphabetical", default: true },
            { label: "Z-A", value: "reverse" },
            { label: "Recent", value: "recent" },
        ],
        onChange: () => {
            if (!running) return;
            refreshThemeList(true);
        },
    },
    autoRefresh: {
        type: OptionType.BOOLEAN,
        description: "Auto-refresh theme list when changes are detected",
        default: true,
        onChange: () => restartWatcher(),
    },
    showNotifications: {
        type: OptionType.BOOLEAN,
        description: "Show notifications when themes are added/removed",
        default: true,
    },
});

definePlugin({
    name: "QuickThemeSwitcher",
    description: "Quickly switch between themes using keyboard shortcuts.",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "prism", id: "390884143749136386" }],
    settings,

    start() {
        running = true;
        refreshThemeList(true);
        updateHeaderButton();
        restartWatcher();
    },

    stop() {
        running = false;
        applySeq++;
        if (fileWatcher !== null) {
            clearInterval(fileWatcher);
            fileWatcher = null;
        }
        removeHeaderBtn?.();
        removeHeaderBtn = undefined;
        clearActiveStyle();
        themeList = [];
        currentIndex = -1;
        lastThemeCount = 0;
    },

    commands: [
        {
            name: "themeswitch",
            description: "List, cycle, enable, disable, reload, or manage local and online themes",
            usage: "/themeswitch [next|prev|on|off|reload|add <url>|remove <url>|<themeName>]",
            execute(ctx) {
                const arg = (ctx.args[0] || "").trim().toLowerCase();
                if (!arg || arg === "list") {
                    refreshThemeList(true);
                    messages.sendBotMessage(
                        ctx.channelId,
                        themeList.length
                            ? `Available themes (${themeList.length}): ${themeList.map(t => `${t.name}${t.type === "online" ? " (online)" : ""}${t.id === activeThemeId ? " [active]" : ""}`).join(", ")}`
                            : "No themes found.",
                    );
                } else if (arg === "next" || arg === "prev") {
                    const switched = switchTheme(arg);
                    messages.sendBotMessage(
                        ctx.channelId,
                        switched
                            ? `Applied theme "${switched.name}".`
                            : themeList.length
                                ? "Failed to apply theme."
                                : "No themes found.",
                    );
                } else if (arg === "off" || arg === "disable") {
                    applyTheme(null);
                    messages.sendBotMessage(ctx.channelId, "Disabled active QuickThemeSwitcher theme.");
                } else if (arg === "on" || arg === "enable") {
                    refreshThemeList(true);
                    const target = themeList[Math.max(0, currentIndex)];
                    if (target) {
                        const ok = applyTheme(target);
                        messages.sendBotMessage(
                            ctx.channelId,
                            ok ? `Enabled theme "${target.name}".` : `Failed to enable theme "${target.name}".`,
                        );
                    } else {
                        messages.sendBotMessage(ctx.channelId, "No themes found.");
                    }
                } else if (arg === "reload") {
                    refreshThemeList(true);
                    native.showToast?.(`Reloaded ${themeList.length} themes`, "success");
                    messages.sendBotMessage(ctx.channelId, `Reloaded ${themeList.length} themes.`);
                } else if (arg === "add" && ctx.args[1]) {
                    const url = ctx.args.slice(1).join(" ").trim();
                    const clean = url.replace(/^@(?:light|dark)\s+/, "");
                    if (!clean.startsWith("https://")) {
                        messages.sendBotMessage(ctx.channelId, "Online theme URL must start with https://");
                        return { cancel: true };
                    }
                    const links = getOnlineLinks();
                    if (!links.includes(url)) {
                        storage.set(ONLINE_LINKS_KEY, [...links, url]);
                    }
                    refreshThemeList(false);
                    messages.sendBotMessage(ctx.channelId, `Added online theme link (${getOnlineLinks().length} total).`);
                } else if (arg === "remove" && ctx.args[1]) {
                    const url = ctx.args.slice(1).join(" ").trim();
                    const links = getOnlineLinks().filter(l => l !== url);
                    storage.set(ONLINE_LINKS_KEY, links);
                    if (activeThemeId === url) applyTheme(null);
                    refreshThemeList(false);
                    messages.sendBotMessage(ctx.channelId, `Removed online theme link (${links.length} remaining).`);
                } else {
                    refreshThemeList(true);
                    const query = ctx.rawArgs.trim().toLowerCase();
                    const idx = themeList.findIndex(t => t.name.toLowerCase() === query || t.id.toLowerCase() === query);
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Theme "${ctx.rawArgs.trim()}" not found.`);
                    } else {
                        currentIndex = idx;
                        const ok = applyTheme(themeList[idx]);
                        messages.sendBotMessage(
                            ctx.channelId,
                            ok ? `Applied theme "${themeList[idx].name}".` : `Failed to apply theme "${themeList[idx].name}".`,
                        );
                    }
                }
                return { cancel: true };
            },
        },
    ],
});
