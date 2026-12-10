const { OptionType, definePlugin, definePluginSettings, RestAPI, dataStore, storage, stores, notifications, messages, native } = equicord;

interface SavedSession {
    name: string;
    isNew: boolean;
}

interface AuthSession {
    id_hash: string;
    approx_last_used_time?: string;
    client_info?: {
        os?: string;
        platform?: string;
        location?: string;
    };
}

const LEGACY_STORAGE_KEY = "savedSessions";
let pollTimer: number | null = null;
let running = false;
let checkChain: Promise<AuthSession[]> = Promise.resolve([]);
let cachedSessions: AuthSession[] = [];
let savedSessions: Record<string, SavedSession> = {};
let editingNames: Record<string, string> = {};
let loadedUserKey: string | null = null;

function getDataKey(): string {
    const uid = stores.me()?.id;
    return uid ? `BetterSessions_savedSessions_${uid}` : "BetterSessions_savedSessions_default";
}

function getDefaultName(info?: AuthSession["client_info"]): string {
    return `${info?.os || "Unknown OS"} · ${info?.platform || "Unknown"}`;
}

function formatTimestamp(iso?: string): string {
    if (!iso) return "Unknown";
    const d = new Date(iso);
    return Number.isNaN(d.getTime()) ? String(iso) : d.toLocaleString();
}

async function ensureLoaded(): Promise<void> {
    const key = getDataKey();
    if (loadedUserKey === key) return;
    loadedUserKey = key;

    const fromStore = await dataStore.get<Record<string, SavedSession>>(key);
    if (fromStore && typeof fromStore === "object" && !Array.isArray(fromStore)) {
        savedSessions = { ...fromStore };
        return;
    }

    const legacy = storage.get<unknown>(LEGACY_STORAGE_KEY, null);
    if (legacy && typeof legacy === "object" && !Array.isArray(legacy)) {
        savedSessions = { ...(legacy as Record<string, SavedSession>) };
        await dataStore.set(key, savedSessions);
        return;
    }

    savedSessions = {};
}

async function persistSaved(): Promise<void> {
    const key = getDataKey();
    loadedUserKey = key;
    await dataStore.set(key, savedSessions);
}

function checkNewSessions(notify = true): Promise<AuthSession[]> {
    const run = async (): Promise<AuthSession[]> => {
        try {
            await ensureLoaded();
            const res = await RestAPI.get<{ user_sessions?: AuthSession[]; }>({ url: "/auth/sessions" });
            const sessions = res.body?.user_sessions;
            if (!Array.isArray(sessions)) return cachedSessions;

            cachedSessions = sessions;
            const activeHashes = new Set(sessions.map(s => s?.id_hash).filter((h): h is string => typeof h === "string" && h.length > 0));
            let changed = false;

            for (const s of sessions) {
                if (!s?.id_hash || savedSessions[s.id_hash]) continue;
                savedSessions[s.id_hash] = { name: "", isNew: true };
                changed = true;
                if (notify) {
                    const info = s.client_info ?? {};
                    notifications.show({
                        title: "BetterSessions",
                        body: `New session:\n${info.os || "Unknown OS"} · ${info.platform || "Unknown"} · ${info.location || "Unknown"}`,
                    });
                }
            }

            // Prune sessions that are no longer active.
            if (activeHashes.size > 0) {
                for (const hash of Object.keys(savedSessions)) {
                    if (!activeHashes.has(hash)) {
                        delete savedSessions[hash];
                        changed = true;
                    }
                }
            }

            if (changed) await persistSaved();
            return sessions;
        } catch {
            // Ignore when signed out or offline.
            return cachedSessions;
        }
    };
    const next = checkChain.then(run, run);
    checkChain = next.catch(() => cachedSessions);
    return next;
}

function scheduleCheck(): void {
    if (pollTimer !== null) {
        clearInterval(pollTimer);
        pollTimer = null;
    }
    if (!running || !settings.store.backgroundCheck) return;
    const mins = Math.max(1, Number(settings.store.checkInterval) || 20);
    pollTimer = setInterval(() => {
        void checkNewSessions(true);
    }, mins * 60_000);
}

const settings = definePluginSettings({
    backgroundCheck: {
        type: OptionType.BOOLEAN,
        description: "Check for new sessions in the background, and display notifications when they are detected",
        default: false,
        restartNeeded: true,
        onChange: () => scheduleCheck(),
    },
    checkInterval: {
        description: "How often to check for new sessions in the background (if enabled), in minutes",
        type: OptionType.NUMBER,
        default: 20,
        restartNeeded: true,
        onChange: () => scheduleCheck(),
    },
    sessionsManager: {
        type: OptionType.COMPONENT,
        description: "View active sessions with exact timestamps and assign custom device names.",
        render(): Equicord.UiNode {
            const hasNew = Object.values(savedSessions).some(s => s.isNew);
            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            {
                                type: "button",
                                id: "bs-refresh",
                                label: "Refresh Sessions",
                                tooltip: "Fetch active Discord sessions and exact timestamps",
                                icon: "icons/Retry.svg",
                                variant: "secondary",
                                size: "small",
                                action: "refresh",
                            },
                            {
                                type: "button",
                                id: "bs-dismiss-new",
                                label: "Dismiss NEW Badges",
                                tooltip: "Mark all currently known sessions as seen",
                                icon: "icons/CheckmarkSmall.svg",
                                variant: "secondary",
                                size: "small",
                                disabled: !hasNew,
                                action: "dismiss-new",
                            },
                        ],
                    },
                    ...(cachedSessions.length === 0
                        ? [{ type: "text" as const, text: "No sessions loaded yet. Click Refresh Sessions to inspect active devices.", color: "muted" as const }]
                        : cachedSessions.map((s): Equicord.UiNode => {
                            const saved = savedSessions[s.id_hash];
                            const customName = saved?.name ?? "";
                            const draft = editingNames[s.id_hash] ?? customName;
                            const title = customName ? `${customName}*` : getDefaultName(s.client_info);
                            const badge = saved?.isNew ? " [NEW]" : "";
                            const loc = s.client_info?.location || "Unknown location";
                            const ts = formatTimestamp(s.approx_last_used_time);
                            return {
                                type: "card",
                                gap: 6,
                                padding: 8,
                                bordered: true,
                                children: [
                                    {
                                        type: "row",
                                        gap: 6,
                                        children: [
                                            { type: "icon", icon: "icons/LaptopPhone.svg", size: 16, color: saved?.isNew ? "brand" : "muted" },
                                            { type: "text", text: `${title}${badge}`, weight: 600 },
                                        ],
                                    },
                                    { type: "text", text: `${loc} · Last used: ${ts}`, color: "muted" },
                                    {
                                        type: "row",
                                        gap: 6,
                                        children: [
                                            {
                                                type: "input",
                                                id: `bs-name-${s.id_hash}`,
                                                value: draft,
                                                placeholder: getDefaultName(s.client_info),
                                                action: `draft:${s.id_hash}`,
                                            },
                                            {
                                                type: "button",
                                                id: `bs-save-${s.id_hash}`,
                                                label: "Save",
                                                tooltip: "Save custom device name",
                                                icon: "icons/Pencil.svg",
                                                variant: "primary",
                                                size: "small",
                                                action: `save:${s.id_hash}`,
                                            },
                                            {
                                                type: "button",
                                                id: `bs-reset-${s.id_hash}`,
                                                label: "Reset",
                                                tooltip: "Reset to default device name",
                                                icon: "icons/Retry.svg",
                                                variant: "secondary",
                                                size: "small",
                                                disabled: !customName && !draft,
                                                action: `reset:${s.id_hash}`,
                                            },
                                        ],
                                    },
                                ],
                            };
                        })),
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "refresh") {
                void checkNewSessions(false).then(list => {
                    native.showToast?.(`Loaded ${list.length} active session(s).`, "info");
                });
                return;
            }
            if (action === "dismiss-new") {
                for (const key of Object.keys(savedSessions)) {
                    savedSessions[key] = { ...savedSessions[key], isNew: false };
                }
                void persistSaved();
                native.showToast?.("Dismissed NEW session badges.", "success");
                return;
            }
            if (action.startsWith("draft:") && typeof value === "string") {
                const hash = action.slice(6);
                editingNames[hash] = value;
                return;
            }
            if (action.startsWith("save:")) {
                const hash = action.slice(5);
                const nextName = (editingNames[hash] ?? savedSessions[hash]?.name ?? "").trim();
                savedSessions[hash] = { name: nextName, isNew: false };
                delete editingNames[hash];
                void persistSaved();
                native.showToast?.(nextName ? `Renamed session to "${nextName}"` : "Reset session name", "success");
                return;
            }
            if (action.startsWith("reset:")) {
                const hash = action.slice(6);
                savedSessions[hash] = { name: "", isNew: false };
                delete editingNames[hash];
                void persistSaved();
                native.showToast?.("Reset session name", "success");
            }
        },
    },
});

definePlugin({
    name: "BetterSessions",
    description: "Enhances the sessions (devices) menu. Allows you to view exact timestamps, give each session a custom name, and receive notifications about new sessions.",
    authors: [{ name: "amia", id: "142007603549962240" }],
    tags: ["Notifications", "Customisation", "Utility"],
    settings,

    async start() {
        running = true;
        await ensureLoaded();
        if (!running) return;
        void checkNewSessions(true);
        if (settings.store.backgroundCheck) {
            scheduleCheck();
        }
    },

    stop() {
        running = false;
        if (pollTimer !== null) {
            clearInterval(pollTimer);
            pollTimer = null;
        }
        cachedSessions = [];
        editingNames = {};
        loadedUserKey = null;
    },

    gateway: {
        READY() {
            loadedUserKey = null;
            void checkNewSessions(true);
        },
    },

    commands: [
        {
            name: "sessions",
            description: "List, rename, reset, or dismiss active Discord sessions",
            usage: "/sessions [rename <index> <name>|reset <index>|dismiss]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "dismiss") {
                    for (const key of Object.keys(savedSessions)) {
                        savedSessions[key] = { ...savedSessions[key], isNew: false };
                    }
                    void persistSaved();
                    messages.sendBotMessage(ctx.channelId, "Dismissed all NEW session badges.");
                    return { cancel: true };
                }
                if (sub === "rename" || sub === "reset") {
                    const idx = Number(ctx.args[1]) - 1;
                    const newName = sub === "rename" ? ctx.args.slice(2).join(" ").trim() : "";
                    void checkNewSessions(false).then(list => {
                        const target = Number.isInteger(idx) && idx >= 0 ? list[idx] : undefined;
                        if (!target) {
                            messages.sendBotMessage(ctx.channelId, "BetterSessions: session index not found.");
                            return;
                        }
                        savedSessions[target.id_hash] = { name: newName, isNew: false };
                        void persistSaved();
                        messages.sendBotMessage(
                            ctx.channelId,
                            newName
                                ? `Renamed session #${idx + 1} to "${newName}*".`
                                : `Reset session #${idx + 1} to default name (${getDefaultName(target.client_info)}).`,
                        );
                    });
                    return { cancel: true };
                }

                void checkNewSessions(false).then(list => {
                    if (!list.length) {
                        messages.sendBotMessage(ctx.channelId, "BetterSessions: no active sessions found.");
                        return;
                    }
                    const lines = list.map((s, idx) => {
                        const saved = savedSessions[s.id_hash];
                        const label = saved?.name ? `${saved.name}*` : getDefaultName(s.client_info);
                        const tag = saved?.isNew ? " [NEW]" : "";
                        const loc = s.client_info?.location || "Unknown";
                        return `${idx + 1}. ${label}${tag} — ${loc} · ${formatTimestamp(s.approx_last_used_time)}`;
                    });
                    messages.sendBotMessage(ctx.channelId, `Active sessions (${list.length}):\n${lines.join("\n")}`);
                });
                return { cancel: true };
            },
        },
    ],
});
