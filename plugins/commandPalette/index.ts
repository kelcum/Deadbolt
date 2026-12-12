import { evaluateExpression, fuzzyScore } from "./evaluator";

const {
    OptionType,
    definePlugin,
    definePluginSettings,
    commands,
    ui,
    storage,
    messages,
    native,
    userSettings,
    RestAPI,
    stores,
    styles,
    cloud,
} = equicord;

const HOTKEY_KEY = "hotkey";
const FRECENCY_KEY = "frecency";
const PINS_KEY = "pins";
const ALIASES_KEY = "aliases";
const CUSTOM_COMMANDS_KEY = "customCommands";
const DEFAULT_HOTKEY = "Ctrl+Shift+P";
const DAY_MS = 86_400_000;

interface UsageEntry {
    count: number;
    last: number;
}

type CustomCommandKind = "url" | "message";

interface CustomCommandData {
    id: string;
    name: string;
    kind: CustomCommandKind;
    value: string;
}

interface PaletteEntry {
    id: string;
    title: string;
    subtitle?: string;
    section: string;
    keywords?: string[];
}

const STATUS_LABELS: Record<string, string> = {
    online: "Online",
    idle: "Idle",
    dnd: "Do Not Disturb",
    invisible: "Invisible",
};

const THEMES = [
    { value: "light", label: "Light", aliases: ["light"] },
    { value: "darker", label: "Ash", aliases: ["ash", "darker"] },
    { value: "dark", label: "Dark", aliases: ["dark"] },
    { value: "midnight", label: "Onyx", aliases: ["onyx", "midnight"] },
] as const;

const BUILTIN_ENTRIES: PaletteEntry[] = [
    {
        id: "discord.setStatus",
        title: "palette status <online|idle|dnd|invisible>",
        subtitle: "Set Discord status",
        section: "Discord",
        keywords: ["status", "online", "idle", "dnd", "invisible", "presence"],
    },
    {
        id: "discord.toggleTheme",
        title: "palette theme [light|ash|dark|onyx]",
        subtitle: "Cycle or set Discord theme",
        section: "Discord",
        keywords: ["theme", "light", "ash", "dark", "onyx", "appearance"],
    },
    {
        id: "discord.sendDm",
        title: "palette dm <userId> <message>",
        subtitle: "Send a direct message to a user",
        section: "Discord",
        keywords: ["dm", "message", "friend", "direct"],
    },
    {
        id: "equicord.devtools",
        title: "palette devtools",
        subtitle: "Toggle Developer Tools",
        section: "Equicord",
        keywords: ["devtools", "console", "debug", "inspect"],
    },
    {
        id: "equicord.quickCss",
        title: "palette quickcss",
        subtitle: "Inspect and copy current QuickCSS",
        section: "Equicord",
        keywords: ["css", "quickcss", "style", "theme"],
    },
    {
        id: "equicord.cloud",
        title: "palette cloud",
        subtitle: "Show Equicord Cloud sync status",
        section: "Equicord",
        keywords: ["cloud", "sync", "backup", "settings"],
    },
    {
        id: "navigation.servers",
        title: "palette servers [query]",
        subtitle: "Search cached servers",
        section: "Navigation",
        keywords: ["guild", "server", "jump"],
    },
    {
        id: "navigation.channels",
        title: "palette channels [query]",
        subtitle: "Search cached channels",
        section: "Navigation",
        keywords: ["channel", "jump"],
    },
    {
        id: "navigation.friends",
        title: "palette friends [query]",
        subtitle: "Search friends for DMing",
        section: "Navigation",
        keywords: ["friend", "dm", "user"],
    },
    {
        id: "custom.manage",
        title: "palette custom <add|list|remove|run>",
        subtitle: "Manage and run custom palette commands",
        section: "Custom",
        keywords: ["custom", "create", "new", "command", "url", "message"],
    },
    {
        id: "palette.pin",
        title: "palette pin <id>",
        subtitle: "Pin or unpin a command to boost ranking",
        section: "CommandPalette",
        keywords: ["pin", "unpin", "favorite"],
    },
    {
        id: "palette.alias",
        title: "palette alias <id> [alias]",
        subtitle: "Set or clear a search alias for a command",
        section: "CommandPalette",
        keywords: ["alias", "shortcut", "rename"],
    },
    {
        id: "palette.calculator",
        title: "palette <math expression>",
        subtitle: "Evaluate math (e.g. 25% of 400, sqrt(144))",
        section: "Calculator",
        keywords: ["calc", "math", "calculator", "evaluate"],
    },
];

function currentHotkey(): string {
    return storage.get<string>(HOTKEY_KEY, DEFAULT_HOTKEY) || DEFAULT_HOTKEY;
}

function loadFrecencyMap(): Record<string, UsageEntry> {
    const raw = storage.get<Record<string, UsageEntry>>(FRECENCY_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
}

function recordUse(commandId: string): void {
    const map = loadFrecencyMap();
    const prev = map[commandId];
    map[commandId] = { count: (prev?.count ?? 0) + 1, last: Date.now() };
    storage.set(FRECENCY_KEY, map as unknown as Equicord.Json);
}

function frecencyScore(commandId: string, map: Record<string, UsageEntry>): number {
    const entry = map[commandId];
    if (!entry) return 0;
    const age = Date.now() - entry.last;
    const recency = age < DAY_MS ? 1 : age < 7 * DAY_MS ? 0.6 : age < 30 * DAY_MS ? 0.3 : 0.1;
    return Math.min(entry.count, 20) * recency;
}

function loadPinsList(): string[] {
    const raw = storage.get<string[]>(PINS_KEY, []);
    return Array.isArray(raw) ? raw : [];
}

function togglePin(commandId: string): boolean {
    const pins = loadPinsList();
    const exists = pins.includes(commandId);
    const next = exists ? pins.filter(id => id !== commandId) : [...pins, commandId];
    storage.set(PINS_KEY, next);
    return !exists;
}

function loadAliasesMap(): Record<string, string> {
    const raw = storage.get<Record<string, string>>(ALIASES_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {};
}

function setAlias(commandId: string, alias: string): void {
    const map = loadAliasesMap();
    const trimmed = alias.trim();
    if (trimmed) map[commandId] = trimmed;
    else delete map[commandId];
    storage.set(ALIASES_KEY, map);
}

function loadCustomCommands(): CustomCommandData[] {
    const raw = storage.get<CustomCommandData[]>(CUSTOM_COMMANDS_KEY, []);
    return Array.isArray(raw) ? raw : [];
}

function saveCustomCommands(list: CustomCommandData[]): void {
    storage.set(CUSTOM_COMMANDS_KEY, list as unknown as Equicord.Json);
}

function rankEntries(query: string, entries: PaletteEntry[]): PaletteEntry[] {
    const frecency = loadFrecencyMap();
    const pins = new Set(loadPinsList());
    const aliases = loadAliasesMap();

    if (!query.trim()) {
        return [...entries].sort((a, b) => {
            const aPin = pins.has(a.id) ? 1 : 0;
            const bPin = pins.has(b.id) ? 1 : 0;
            if (aPin !== bPin) return bPin - aPin;
            return frecencyScore(b.id, frecency) - frecencyScore(a.id, frecency);
        });
    }

    const ranked: { entry: PaletteEntry; score: number; }[] = [];
    for (const entry of entries) {
        let score = fuzzyScore(query, entry.title);
        const alias = aliases[entry.id];
        if (alias) score = Math.max(score, fuzzyScore(query, alias) * 1.3);
        for (const kw of entry.keywords ?? []) {
            score = Math.max(score, fuzzyScore(query, kw) * 0.7);
        }
        if (entry.subtitle) score = Math.max(score, fuzzyScore(query, entry.subtitle) * 0.4);
        score = Math.max(score, fuzzyScore(query, entry.section) * 0.3);
        if (score <= 0) continue;

        score += frecencyScore(entry.id, frecency) * 8;
        if (pins.has(entry.id)) score += 40;
        ranked.push({ entry, score });
    }

    return ranked.sort((a, b) => b.score - a.score).map(item => item.entry);
}

function gatherAllEntries(): PaletteEntry[] {
    const slashEntries: PaletteEntry[] = commands.list().map(c => ({
        id: `cmd.${c.name}`,
        title: `/${c.name}`,
        subtitle: c.description,
        section: c.plugin,
        keywords: [c.name, c.plugin],
    }));

    const customEntries: PaletteEntry[] = loadCustomCommands().map(c => ({
        id: `custom.${c.id}`,
        title: `palette custom run ${c.name}`,
        subtitle: c.kind === "url" ? `Open URL: ${c.value}` : `Message: ${c.value}`,
        section: "Custom",
        keywords: [c.name, c.kind, "custom"],
    }));

    return [...slashEntries, ...customEntries, ...BUILTIN_ENTRIES];
}

const settings = definePluginSettings({
    hotkey: {
        type: OptionType.COMPONENT,
        description: "Open palette hotkey",
        render(): Equicord.UiNode {
            const current = currentHotkey();
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Open palette hotkey", weight: 600 },
                    {
                        type: "input",
                        id: "cp-hotkey",
                        value: current,
                        placeholder: DEFAULT_HOTKEY,
                        action: "set-hotkey",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const next = value.trim() || DEFAULT_HOTKEY;
                storage.set(HOTKEY_KEY, next);
                ui.headerBar.update("command-palette", {
                    tooltip: `Command Palette (${next})`,
                    hotkey: next,
                });
            }
        },
    },
    closeAfterExecute: {
        description: "Close the palette after running a command.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

let removeHeader: (() => void) | null = null;

async function runSendDm(channelId: string, userId: string, content: string): Promise<void> {
    try {
        const dmRes = await RestAPI.post<{ id?: string; }>({
            url: "/users/@me/channels",
            body: { recipient_id: userId },
        });
        const dmChannelId = dmRes.body?.id;
        if (!dmChannelId) {
            native.showToast?.("Unable to open a DM with that user.", "danger");
            return;
        }
        await RestAPI.post({
            url: `/channels/${dmChannelId}/messages`,
            body: { content },
        });
        const user = stores.user(userId);
        const label = user?.global_name || user?.globalName || user?.username || userId;
        native.showToast?.(`Message sent to ${label}.`, "success");
    } catch {
        messages.sendBotMessage(channelId, `CommandPalette: Failed to send DM to ${userId}.`);
    }
}

function handleCustomSubcommand(channelId: string, rawRest: string): Equicord.TextCommandResult {
    const parts = rawRest.trim().split(/\s+/).filter(Boolean);
    const sub = (parts[0] ?? "list").toLowerCase();
    const list = loadCustomCommands();

    if (sub === "list") {
        if (!list.length) {
            messages.sendBotMessage(channelId, "CommandPalette: No custom commands yet. Use `/palette custom add <name> <url|message> <value>`.");
            return { cancel: true };
        }
        const lines = list.map(c => `• ${c.name} [${c.kind}]: ${c.value}`);
        messages.sendBotMessage(channelId, `Custom Commands (${list.length}):\n${lines.join("\n")}`);
        return { cancel: true };
    }

    if (sub === "add") {
        const name = parts[1];
        const kind = (parts[2] ?? "").toLowerCase() as CustomCommandKind;
        const value = rawRest.trim().replace(/^add\s+\S+\s+\S+\s*/i, "").trim();
        if (!name || (kind !== "url" && kind !== "message") || !value) {
            messages.sendBotMessage(channelId, "Usage: /palette custom add <name> <url|message> <value>");
            return { cancel: true };
        }
        if (kind === "url" && !/^https?:\/\/\S+$/i.test(value)) {
            messages.sendBotMessage(channelId, "CommandPalette: Enter a valid http(s) URL.");
            return { cancel: true };
        }
        const existingIdx = list.findIndex(c => c.name.toLowerCase() === name.toLowerCase());
        const item: CustomCommandData = {
            id: existingIdx >= 0 ? list[existingIdx].id : `cc_${Date.now().toString(36)}`,
            name,
            kind,
            value,
        };
        const next = existingIdx >= 0 ? list.map((c, i) => (i === existingIdx ? item : c)) : [...list, item];
        saveCustomCommands(next);
        native.showToast?.(existingIdx >= 0 ? "Command saved." : "Command created.", "success");
        return { cancel: true };
    }

    if (sub === "remove" || sub === "delete") {
        const name = parts.slice(1).join(" ").trim();
        if (!name) {
            messages.sendBotMessage(channelId, "Usage: /palette custom remove <name>");
            return { cancel: true };
        }
        const next = list.filter(c => c.name.toLowerCase() !== name.toLowerCase());
        if (next.length === list.length) {
            messages.sendBotMessage(channelId, `CommandPalette: Custom command "${name}" not found.`);
            return { cancel: true };
        }
        saveCustomCommands(next);
        native.showToast?.("Command deleted.", "success");
        return { cancel: true };
    }

    if (sub === "run") {
        const name = parts.slice(1).join(" ").trim();
        const found = list.find(c => c.name.toLowerCase() === name.toLowerCase());
        if (!found) {
            messages.sendBotMessage(channelId, `CommandPalette: Custom command "${name}" not found.`);
            return { cancel: true };
        }
        recordUse(`custom.${found.id}`);
        if (found.kind === "url") {
            native.openExternal?.(found.value);
            native.showToast?.(`Opened ${found.name}.`, "info");
            return { cancel: true };
        }
        return { content: found.value };
    }

    messages.sendBotMessage(channelId, "Usage: /palette custom <add|list|remove|run>");
    return { cancel: true };
}

definePlugin({
    name: "CommandPalette",
    description: "Raycast style command palette for running actions anywhere in Discord",
    tags: ["Customisation", "Commands", "Shortcuts"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    settings,

    start() {
        const hotkey = currentHotkey();
        removeHeader = ui.headerBar.add("command-palette", {
            icon: "icons/MagnifyingGlass.svg",
            tooltip: `Command Palette (${hotkey})`,
            hotkey,
            onClick() {
                const shortcut = currentHotkey();
                const all = rankEntries("", gatherAllEntries());
                const pins = new Set(loadPinsList());
                const lines = all.slice(0, 20).map(e => `${pins.has(e.id) ? "★ " : ""}${e.title} (${e.section}) — ${e.subtitle ?? ""}`);
                const summary = [
                    `Shortcut: ${shortcut} | Entries: ${all.length} | Pinned: ${pins.size}`,
                    lines.length ? `\n${lines.join("\n")}` : "\nNo commands registered.",
                    all.length > 20 ? `\n...and ${all.length - 20} more (use /palette <query> to filter).` : null,
                ].filter((line): line is string => Boolean(line)).join("\n");

                ui.modals.confirm({
                    title: `Command Palette (${all.length})`,
                    body: summary,
                    confirmText: "Copy Command List",
                    onConfirm() {
                        const text = all.map(e => `${e.title} (${e.section}) — ${e.subtitle ?? ""}`).join("\n");
                        native.copyToClipboard?.(text || "No commands registered.");
                        native.showToast?.(`Copied ${all.length} command(s) to clipboard.`, "success");
                    },
                });
            },
        });
    },

    stop() {
        removeHeader?.();
        removeHeader = null;
    },

    commands: [
        {
            name: "palette",
            description: "Search all registered Equicord commands and actions",
            usage: "/palette [query | math | status | theme | dm | servers | channels | friends | custom | pin | alias | devtools | quickcss | cloud]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                const lower = raw.toLowerCase();

                if (lower === "devtools") {
                    recordUse("equicord.devtools");
                    native.toggleDevTools?.();
                    return { cancel: true };
                }

                if (lower === "quickcss") {
                    recordUse("equicord.quickCss");
                    const css = styles.getQuickCss();
                    native.copyToClipboard?.(css);
                    messages.sendBotMessage(
                        ctx.channelId,
                        css ? `QuickCSS (${css.length} chars) copied to clipboard.` : "QuickCSS is currently empty.",
                    );
                    return { cancel: true };
                }

                if (lower === "cloud") {
                    recordUse("equicord.cloud");
                    const st = cloud.status();
                    messages.sendBotMessage(
                        ctx.channelId,
                        `Cloud Sync: ${st.authenticated ? "Authenticated" : "Not signed in"} | Sync: ${st.settingsSync ? "Enabled" : "Disabled"} | Direction: ${st.direction} | URL: ${st.url}`,
                    );
                    return { cancel: true };
                }

                if (lower === "theme" || lower.startsWith("theme ")) {
                    recordUse("discord.toggleTheme");
                    const requested = lower.slice(5).trim();
                    let nextTheme = THEMES[0] as typeof THEMES[number];
                    if (requested) {
                        const match = THEMES.find(t => (t.aliases as readonly string[]).includes(requested));
                        if (!match) {
                            messages.sendBotMessage(ctx.channelId, "Usage: /palette theme [light|ash|dark|onyx]");
                            return { cancel: true };
                        }
                        nextTheme = match;
                    } else {
                        const current = String(userSettings.get("theme", "dark")).toLowerCase();
                        const idx = THEMES.findIndex(t => t.value === current);
                        nextTheme = THEMES[(idx + 1) % THEMES.length];
                    }
                    void userSettings.update({ theme: nextTheme.value })
                        .then(() => native.showToast?.(`Theme set to ${nextTheme.label}.`, "success"))
                        .catch(() => native.showToast?.("Failed to update theme.", "danger"));
                    return { cancel: true };
                }

                if (lower.startsWith("status ")) {
                    recordUse("discord.setStatus");
                    const target = lower.slice(7).trim();
                    const label = STATUS_LABELS[target];
                    if (!label) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /palette status <online|idle|dnd|invisible>");
                        return { cancel: true };
                    }
                    void userSettings.update({ status: target })
                        .then(() => native.showToast?.(`Status set to ${label}.`, "success"))
                        .catch(() => native.showToast?.("Failed to update status.", "danger"));
                    return { cancel: true };
                }

                if (lower.startsWith("dm ")) {
                    recordUse("discord.sendDm");
                    const rest = raw.slice(3).trim();
                    const spaceIdx = rest.indexOf(" ");
                    const rawTarget = (spaceIdx === -1 ? rest : rest.slice(0, spaceIdx)).replace(/^<@!?(\d+)>$/, "$1");
                    const text = spaceIdx === -1 ? "" : rest.slice(spaceIdx + 1).trim();
                    if (!/^\d{17,20}$/.test(rawTarget) || !text) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /palette dm <userId> <message>");
                        return { cancel: true };
                    }
                    void runSendDm(ctx.channelId, rawTarget, text);
                    return { cancel: true };
                }

                if (lower === "servers" || lower.startsWith("servers ")) {
                    recordUse("navigation.servers");
                    const q = raw.slice(7).trim();
                    const guilds = stores.guilds().filter(g => !q || fuzzyScore(q, String(g.name || "")) > 0);
                    const lines = guilds.slice(0, 15).map(g => `• ${g.name || "Unnamed"} (${g.id})`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Servers (${guilds.length}):\n${lines.join("\n")}` : "No matching servers.");
                    return { cancel: true };
                }

                if (lower === "channels" || lower.startsWith("channels ")) {
                    recordUse("navigation.channels");
                    const q = raw.slice(8).trim();
                    const chans = stores.channels().filter(c => c.name && (!q || fuzzyScore(q, String(c.name)) > 0));
                    const lines = chans.slice(0, 15).map(c => `• #${c.name} (<#${c.id}>)`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Channels (${chans.length}):\n${lines.join("\n")}` : "No matching channels.");
                    return { cancel: true };
                }

                if (lower === "friends" || lower.startsWith("friends ")) {
                    recordUse("navigation.friends");
                    const q = raw.slice(7).trim();
                    const friends = stores.friends()
                        .map(rel => stores.user(String(rel.id || rel.user?.id || "")) ?? rel.user)
                        .filter((u): u is Record<string, any> => Boolean(u && u.id))
                        .filter(u => !q || fuzzyScore(q, String(u.global_name || u.globalName || u.username || "")) > 0);
                    const lines = friends.slice(0, 15).map(u => `• ${u.global_name || u.globalName || u.username} (@${u.username} — ${u.id})`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Friends (${friends.length}):\n${lines.join("\n")}` : "No matching friends.");
                    return { cancel: true };
                }

                if (lower === "custom" || lower.startsWith("custom ")) {
                    return handleCustomSubcommand(ctx.channelId, raw.slice(6));
                }

                if (lower.startsWith("pin ")) {
                    const targetId = raw.slice(4).trim();
                    if (!targetId) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /palette pin <commandId>");
                        return { cancel: true };
                    }
                    const pinned = togglePin(targetId);
                    native.showToast?.(pinned ? `Pinned ${targetId}.` : `Unpinned ${targetId}.`, "info");
                    return { cancel: true };
                }

                if (lower.startsWith("alias ")) {
                    const rest = raw.slice(6).trim();
                    const spaceIdx = rest.indexOf(" ");
                    const targetId = spaceIdx === -1 ? rest : rest.slice(0, spaceIdx);
                    const aliasVal = spaceIdx === -1 ? "" : rest.slice(spaceIdx + 1).trim();
                    if (!targetId) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /palette alias <commandId> [alias]");
                        return { cancel: true };
                    }
                    setAlias(targetId, aliasVal);
                    native.showToast?.(aliasVal ? `Alias "${aliasVal}" set for ${targetId}.` : `Cleared alias for ${targetId}.`, "info");
                    return { cancel: true };
                }

                const calc = raw ? evaluateExpression(raw) : null;
                if (calc) {
                    recordUse("palette.calculator");
                    native.copyToClipboard?.(calc.plain);
                    messages.sendBotMessage(ctx.channelId, `${raw} = ${calc.formatted} (copied to clipboard)`);
                    return { cancel: true };
                }

                const ranked = rankEntries(raw, gatherAllEntries());
                const pins = new Set(loadPinsList());
                const lines = ranked.slice(0, 15).map(e => `${pins.has(e.id) ? "★ " : ""}${e.title} (${e.section}) — ${e.subtitle ?? ""}`);
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length
                        ? `CommandPalette (${ranked.length} match(es)):\n${lines.join("\n")}`
                        : `No commands matching "${raw}".`,
                );
                return { cancel: true };
            },
        },
    ],
});
