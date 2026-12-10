const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const DEFAULT_BASE_URL = "https://decor.fieryflames.dev";
const DEFAULT_CDN_URL = "https://ugc.decor.fieryflames.dev";
const DEFAULT_CLIENT_ID = "1096966363416899624";
const INVITE_KEY = "dXp2SdxDcP";
const GUIDELINES_URL = "https://github.com/decor-discord/.github/blob/main/GUIDELINES.md";
const CACHE_KEY = "Decor_usersCache";
const AUTH_KEY = "decor-auth-tokens";
const DECORATION_FETCH_COOLDOWN = 1000 * 60 * 60 * 4; // 4 hours

interface Decoration {
    hash: string;
    animated?: boolean;
    alt?: string | null;
    authorId?: string | null;
    reviewed?: boolean | null;
    presetId?: string | null;
}

interface DecorPreset {
    id: string;
    name: string;
    description: string | null;
    decorations: Decoration[];
    authorIds?: string[];
}

let userDecorations: Record<string, string> = {};
const fetchedAt = new Map<string, number>();
const fetchQueue = new Set<string>();
let fetchTimer: number | undefined;
let removeSection: (() => void) | null = null;
let removeUserContext: (() => void) | null = null;
let cdnUrl = DEFAULT_CDN_URL;
let clientId = DEFAULT_CLIENT_ID;
let presets: DecorPreset[] = [];
let ownDecorations: Decoration[] = [];
let selectedDecoration: Decoration | null = null;
let selectedHash = "";
let authTokens: Record<string, string> = {};
let active = false;

function baseUrl(): string {
    return (settings.store.baseUrl || DEFAULT_BASE_URL).replace(/\/+$/, "");
}

function decorationToAsset(dec: Pick<Decoration, "hash" | "animated">): string {
    if (dec.hash.startsWith("a_")) return dec.hash;
    return `${dec.animated ? "a_" : ""}${dec.hash}`;
}

function decorateUrl(asset: string, canAnimate = true): string {
    const parts = asset.split("_");
    if (asset.startsWith("a_") && !canAnimate) parts.shift();
    return `${cdnUrl}/${encodeURIComponent(parts.join("_"))}.png`;
}

function getToken(): string {
    const meId = stores.me()?.id || "";
    return meId ? (authTokens[meId] || "") : "";
}

function findDecorationByHash(hash: string): { decoration: Decoration; preset?: DecorPreset } | null {
    const own = ownDecorations.find(d => d.hash === hash || decorationToAsset(d) === hash);
    if (own) return { decoration: own };
    for (const preset of presets) {
        const dec = (preset.decorations ?? []).find(d => d.hash === hash || decorationToAsset(d) === hash);
        if (dec) return { decoration: dec, preset };
    }
    return null;
}

async function fetchAuthApi(path: string, init?: Equicord.FetchInit): Promise<Equicord.FetchResponse> {
    const token = getToken();
    if (!token) throw new Error("Not authorized with Decor");
    const res = await fetch(`${baseUrl()}/api${path}`, {
        ...init,
        headers: {
            ...(init?.headers ?? {}),
            Authorization: `Bearer ${token}`,
        },
    });
    if (!res.ok) {
        const text = await res.text().catch(() => "");
        throw new Error(text || `HTTP ${res.status}`);
    }
    return res;
}

async function loadConfig(): Promise<void> {
    try {
        const response = await fetch(`${baseUrl()}/api/config`);
        if (!response.ok || !active) return;
        const config = await response.json<{ CDN_URL?: string; CLIENT_ID?: string }>();
        if (config.CDN_URL && /^https:\/\//i.test(config.CDN_URL)) {
            cdnUrl = config.CDN_URL.replace(/\/+$/, "");
        }
        if (config.CLIENT_ID && /^\d{16,21}$/.test(config.CLIENT_ID)) {
            clientId = config.CLIENT_ID;
        }
    } catch {
        // Retain defaults when offline.
    }
}

async function fetchDecorUsers(ids: string[]): Promise<void> {
    if (!ids.length) return;
    try {
        const res = await fetch(`${baseUrl()}/api/users?ids=${encodeURIComponent(JSON.stringify(ids))}`);
        if (!res.ok || !active) return;
        const map = await res.json<Record<string, string | null>>();
        if (map && typeof map === "object") {
            const now = Date.now();
            for (const uid of ids) {
                fetchedAt.set(uid, now);
                const asset = map[uid];
                if (typeof asset === "string" && asset) userDecorations[uid] = asset;
                else if (asset === null) delete userDecorations[uid];
            }
            await dataStore.set(CACHE_KEY, userDecorations);
        }
    } catch {
        // Offline / unreachable
    }
}

async function fetchOwnDecorations(): Promise<void> {
    if (!getToken() || !active) return;
    try {
        const [listRes, curRes] = await Promise.all([
            fetchAuthApi("/users/@me/decorations"),
            fetchAuthApi("/users/@me/decoration"),
        ]);
        if (!active) return;
        const list = await listRes.json<Decoration[]>();
        const current = await curRes.json<Decoration | null>();
        ownDecorations = Array.isArray(list) ? list : [];
        selectedDecoration = current && typeof current === "object" && current.hash ? current : null;
        const meId = stores.me()?.id || "";
        if (meId) {
            if (selectedDecoration) userDecorations[meId] = decorationToAsset(selectedDecoration);
            else delete userDecorations[meId];
            await dataStore.set(CACHE_KEY, userDecorations);
        }
        if (!selectedHash && selectedDecoration?.hash) {
            selectedHash = selectedDecoration.hash;
        } else if (!selectedHash && ownDecorations[0]?.hash) {
            selectedHash = ownDecorations[0].hash;
        }
    } catch {
        // Token may be expired or offline
    }
}

function queueUserFetch(userId: string, force = false): void {
    if (!userId || !active) return;
    const last = fetchedAt.get(userId);
    if (!force && last && Date.now() - last < DECORATION_FETCH_COOLDOWN) return;
    fetchQueue.add(userId);
    if (fetchTimer === undefined) {
        fetchTimer = setTimeout(() => {
            fetchTimer = undefined;
            const batch = [...fetchQueue];
            fetchQueue.clear();
            if (batch.length) void fetchDecorUsers(batch);
        }, 300);
    }
}

async function loadPresets(): Promise<void> {
    try {
        const res = await fetch(`${baseUrl()}/api/decorations/presets`);
        if (!res.ok || !active) {
            native.showToast?.("Failed to load Decor presets.", "warning");
            return;
        }
        const list = await res.json<DecorPreset[]>();
        if (Array.isArray(list)) {
            presets = list;
            if (!selectedHash && list[0]?.decorations?.[0]?.hash) {
                selectedHash = list[0].decorations[0].hash;
            }
            native.showToast?.(`Loaded ${list.length} Decor preset packs.`, "success");
        }
    } catch {
        native.showToast?.("Could not reach Decor API.", "danger");
    }
}

async function equipDecoration(hashOrNull: string | null): Promise<void> {
    const token = getToken();
    if (!token) {
        native.showToast?.("Set your Decor authorization token first to change your decoration.", "warning");
        return;
    }

    const found = hashOrNull ? findDecorationByHash(hashOrNull) : null;
    if (found?.decoration.reviewed === false) {
        native.showToast?.("That decoration is still pending review and cannot be equipped yet.", "warning");
        return;
    }

    const rawHash = found ? found.decoration.hash : (hashOrNull ? hashOrNull.replace(/^a_/, "") : null);
    const boundary = `----EquicordDecor${Date.now().toString(36)}`;
    const body =
        `--${boundary}\r\n` +
        `Content-Disposition: form-data; name="hash"\r\n\r\n` +
        `${rawHash ?? "null"}\r\n` +
        `--${boundary}--\r\n`;
    try {
        await fetchAuthApi("/users/@me/decoration", {
            method: "PUT",
            headers: {
                "Content-Type": `multipart/form-data; boundary=${boundary}`,
            },
            body,
        });
        const meId = stores.me()?.id || "";
        if (meId) {
            if (rawHash) {
                const asset = found ? decorationToAsset(found.decoration) : hashOrNull!;
                userDecorations[meId] = asset;
                selectedDecoration = found?.decoration ?? { hash: rawHash };
            } else {
                delete userDecorations[meId];
                selectedDecoration = null;
            }
            await dataStore.set(CACHE_KEY, userDecorations);
        }
        native.showToast?.(rawHash ? "Decor avatar decoration updated." : "Decor avatar decoration removed.", "success");
    } catch (e: any) {
        native.showToast?.(`Failed to update Decor decoration: ${e?.message || "request failed"}`, "danger");
    }
}

async function deleteOwnDecoration(hash: string): Promise<void> {
    const token = getToken();
    if (!token) {
        native.showToast?.("Authorize with Decor before deleting a decoration.", "warning");
        return;
    }
    try {
        await fetchAuthApi(`/decorations/${encodeURIComponent(hash)}`, { method: "DELETE" });
        ownDecorations = ownDecorations.filter(d => d.hash !== hash);
        if (selectedDecoration?.hash === hash) {
            selectedDecoration = null;
            const meId = stores.me()?.id || "";
            if (meId) {
                delete userDecorations[meId];
                await dataStore.set(CACHE_KEY, userDecorations);
            }
        }
        if (selectedHash === hash) selectedHash = "";
        native.showToast?.("Deleted Decor decoration.", "success");
    } catch (e: any) {
        native.showToast?.(`Failed to delete decoration: ${e?.message || "request failed"}`, "danger");
    }
}

async function inspectDecorForUser(userId: string): Promise<void> {
    const user = stores.user(userId);
    const displayName = user?.global_name || user?.username || userId;
    await fetchDecorUsers([userId]);
    if (!active) return;
    const asset = userDecorations[userId];
    if (!asset) {
        native.showToast?.(`No Decor avatar decoration found for ${displayName}.`, "info");
        return;
    }
    const cdn = decorateUrl(asset, true);
    native.copyToClipboard?.(cdn);
    native.showToast?.(`Copied Decor decoration URL for ${displayName}.`, "success");
    ui.modals.confirm({
        title: `Decor — ${displayName}`,
        body: `Avatar decoration asset: ${asset}\nCDN URL copied to clipboard:\n${cdn}`,
        confirmText: "Open in Browser",
        onConfirm() {
            native.openExternal?.(cdn);
        },
    });
}

function openDecorOAuth(): void {
    const redirectUri = `${baseUrl()}/api/authorize`;
    const url = `https://discord.com/oauth2/authorize?client_id=${encodeURIComponent(clientId)}&response_type=code&scope=identify&redirect_uri=${encodeURIComponent(redirectUri)}`;
    native.openExternal?.(url);
    native.showToast?.("Opened Decor authorization in browser.", "info");
}

const settings = definePluginSettings({
    changeDecoration: {
        type: OptionType.COMPONENT,
        description: "Manage your Decor avatar decoration",
        render(): Equicord.UiNode {
            const meId = stores.me()?.id || "";
            const current = meId ? userDecorations[meId] : undefined;
            const authorized = Boolean(getToken());
            const presetHashes = new Set(presets.flatMap(p => (p.decorations ?? []).map(d => d.hash)));
            const personalDecorations = ownDecorations.filter(d => !presetHashes.has(d.hash));

            const pickerOptions: Array<{ label: string; value: string }> = [];
            for (const dec of personalDecorations) {
                const pending = dec.reviewed === false ? " [Pending review]" : "";
                pickerOptions.push({
                    label: `Your Decorations: ${dec.alt || dec.hash}${pending}`,
                    value: dec.hash,
                });
            }
            for (const preset of presets) {
                for (const dec of preset.decorations ?? []) {
                    pickerOptions.push({
                        label: `${preset.name}: ${dec.alt || dec.hash}`,
                        value: dec.hash,
                    });
                }
            }

            const chosen = selectedHash ? findDecorationByHash(selectedHash) : null;
            const isOwnChosen = Boolean(chosen && chosen.decoration.authorId === meId && meId);
            const hasPendingReview = ownDecorations.some(d => d.reviewed === false);

            const children: Equicord.UiNode[] = [
                {
                    type: "text",
                    text: current
                        ? `Current Decor decoration: ${selectedDecoration?.alt ? `${selectedDecoration.alt} (${current})` : current}`
                        : "No Decor decoration set (or not fetched yet). Use /decor <userId> to look up any user's decoration.",
                    color: current ? "text" : "muted",
                },
                ...(hasPendingReview
                    ? [{
                        type: "notice" as const,
                        icon: "icons/CircleInformation.svg",
                        color: "info" as const,
                        text: "You have a decoration pending review. Join Decor's Discord server to receive review updates.",
                    }]
                    : []),
                {
                    type: "row",
                    gap: 8,
                    wrap: true,
                    children: [
                        { type: "button", id: "decor-refresh", label: "Refresh", icon: "icons/Refresh.svg", variant: "secondary", action: "refresh" },
                        { type: "button", id: "decor-presets", label: "Load Presets", icon: "icons/Sparkles.svg", variant: "primary", action: "load-presets" },
                        ...(current
                            ? [
                                { type: "button" as const, id: "decor-copy", label: "Copy CDN URL", icon: "icons/Copy.svg", variant: "secondary" as const, action: "copy-current" },
                                { type: "button" as const, id: "decor-copy-hash", label: "Copy Hash", icon: "icons/Copy.svg", variant: "secondary" as const, action: "copy-hash" },
                                { type: "button" as const, id: "decor-open", label: "Preview", icon: "icons/LinkExternalSmall.svg", variant: "secondary" as const, action: "open-current" },
                                { type: "button" as const, id: "decor-remove", label: "Remove Decoration", icon: "icons/Trash.svg", variant: "danger_secondary" as const, action: "remove" },
                            ]
                            : []),
                    ],
                },
            ];

            if (pickerOptions.length > 0) {
                const effectiveSelected = pickerOptions.some(o => o.value === selectedHash)
                    ? selectedHash
                    : pickerOptions[0].value;
                children.push(
                    {
                        type: "select",
                        id: "decor-preset-select",
                        value: effectiveSelected,
                        options: pickerOptions.slice(0, 80),
                        action: "select-preset",
                    },
                    {
                        type: "row",
                        gap: 8,
                        wrap: true,
                        children: [
                            {
                                type: "button",
                                id: "decor-equip",
                                label: "Equip Selected",
                                icon: "icons/ImageSparkle.svg",
                                variant: "positive",
                                disabled: chosen?.decoration.reviewed === false,
                                action: "equip-selected",
                            },
                            ...(chosen?.preset
                                ? [{
                                    type: "button" as const,
                                    id: "decor-copy-preset",
                                    label: "Copy Preset ID",
                                    icon: "icons/Copy.svg",
                                    variant: "secondary" as const,
                                    action: "copy-preset-id",
                                }]
                                : []),
                            ...(isOwnChosen
                                ? [{
                                    type: "button" as const,
                                    id: "decor-delete-own",
                                    label: "Delete Own Decoration",
                                    icon: "icons/Trash.svg",
                                    variant: "danger" as const,
                                    action: "delete-selected",
                                }]
                                : []),
                        ],
                    },
                );
            }

            children.push(
                { type: "divider" },
                {
                    type: "input",
                    id: "decor-token",
                    value: getToken(),
                    placeholder: "Decor Bearer token (for equipping/managing your decorations)",
                    action: "set-token",
                },
                {
                    type: "row",
                    gap: 8,
                    wrap: true,
                    children: [
                        { type: "button", id: "decor-oauth", label: "Authorize in Browser", icon: "icons/LinkExternalSmall.svg", variant: "secondary", size: "small", action: "authorize" },
                        { type: "button", id: "decor-discord", label: "Discord Server", icon: "icons/Group.svg", variant: "secondary", size: "small", action: "open-discord" },
                        { type: "button", id: "decor-guidelines", label: settings.store.agreedToGuidelines ? "Guidelines (Agreed)" : "Review Guidelines", icon: "icons/BookCheck.svg", variant: "secondary", size: "small", action: "guidelines" },
                        ...(authorized
                            ? [{ type: "button" as const, id: "decor-logout", label: "Log Out", icon: "icons/DoorExit.svg", variant: "danger_secondary" as const, size: "small" as const, action: "logout" }]
                            : []),
                    ],
                },
            );

            return { type: "stack", gap: 8, children };
        },
        onAction(action: string, value?: string) {
            const meId = stores.me()?.id || "";
            if (action === "refresh" && meId) {
                void Promise.all([fetchDecorUsers([meId]), fetchOwnDecorations()]).then(() =>
                    native.showToast?.("Decor: refreshed current user.", "info"),
                );
            } else if (action === "load-presets") {
                void loadPresets();
            } else if (action === "select-preset" && value) {
                selectedHash = value;
            } else if (action === "equip-selected" && selectedHash) {
                void equipDecoration(selectedHash);
            } else if (action === "remove") {
                void equipDecoration(null);
            } else if (action === "delete-selected" && selectedHash) {
                const targetHash = selectedHash;
                const target = findDecorationByHash(targetHash)?.decoration;
                ui.modals.confirm({
                    title: "Delete Decoration",
                    body: `Are you sure you want to delete ${target?.alt || targetHash}?`,
                    confirmText: "Delete",
                    onConfirm() {
                        void deleteOwnDecoration(targetHash);
                    },
                });
            } else if (action === "copy-current" && meId && userDecorations[meId]) {
                native.copyToClipboard?.(decorateUrl(userDecorations[meId], true));
                native.showToast?.("Copied Decor CDN URL.", "success");
            } else if (action === "copy-hash") {
                const hash = selectedHash || (meId ? userDecorations[meId] : "");
                if (hash) {
                    native.copyToClipboard?.(hash.replace(/^a_/, ""));
                    native.showToast?.("Copied decoration hash.", "success");
                }
            } else if (action === "copy-preset-id" && selectedHash) {
                const preset = findDecorationByHash(selectedHash)?.preset;
                if (preset) {
                    native.copyToClipboard?.(preset.id);
                    native.showToast?.(`Copied preset ID: ${preset.id}`, "success");
                }
            } else if (action === "open-current" && meId && userDecorations[meId]) {
                native.openExternal?.(decorateUrl(userDecorations[meId], true));
            } else if (action === "set-token" && meId) {
                const tok = (value ?? "").trim();
                if (tok) authTokens[meId] = tok;
                else delete authTokens[meId];
                void dataStore.set(AUTH_KEY, authTokens);
                if (tok) void fetchOwnDecorations();
                else {
                    ownDecorations = [];
                    selectedDecoration = null;
                }
            } else if (action === "authorize") {
                openDecorOAuth();
            } else if (action === "open-discord") {
                native.openExternal?.(`https://discord.gg/${INVITE_KEY}`);
            } else if (action === "guidelines") {
                ui.modals.confirm({
                    title: "Hold on — Decor Guidelines",
                    body: `By submitting a decoration, you agree to the Decor guidelines (${GUIDELINES_URL}). Not reading these guidelines may get your account suspended from creating more decorations in the future.`,
                    confirmText: "Agree & Open Guidelines",
                    onConfirm() {
                        settings.store.agreedToGuidelines = true;
                        native.openExternal?.(GUIDELINES_URL);
                        native.showToast?.("Marked Decor guidelines as agreed.", "success");
                    },
                });
            } else if (action === "logout" && meId) {
                ui.modals.confirm({
                    title: "Log Out",
                    body: "Are you sure you want to log out of Decor?",
                    confirmText: "Log Out",
                    onConfirm() {
                        delete authTokens[meId];
                        ownDecorations = [];
                        selectedDecoration = null;
                        void dataStore.set(AUTH_KEY, authTokens);
                        native.showToast?.("Logged out of Decor.", "info");
                    },
                });
            }
        },
    },
    baseUrl: {
        type: OptionType.STRING,
        hidden: true,
        description: "Decor api url",
        default: DEFAULT_BASE_URL,
    },
    agreedToGuidelines: {
        type: OptionType.BOOLEAN,
        description: "Agreed to guidelines",
        hidden: true,
        default: false,
    },
});

definePlugin({
    name: "Decor",
    description: "Create and use your own custom avatar decorations, or pick your favorite from the presets.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Fiery", id: "890228870559698955" }],
    settings,

    async start() {
        active = true;
        const [saved, savedTokens] = await Promise.all([
            dataStore.get<Record<string, string>>(CACHE_KEY),
            dataStore.get<Record<string, string>>(AUTH_KEY),
        ]);
        if (!active) return;

        if (saved && typeof saved === "object") userDecorations = { ...saved };
        if (savedTokens && typeof savedTokens === "object") authTokens = { ...savedTokens };

        removeUserContext = ui.contextMenus.add("user-context", {
            id: "decor-inspect-user",
            label: "Inspect Decor Decoration",
            icon: "icons/ImageSparkle.svg",
            onClick(event) {
                const userId = event.userId || "";
                if (userId) void inspectDecorForUser(userId);
            },
        });

        await loadConfig();
        if (!active) return;
        const meId = stores.me()?.id;
        if (meId) {
            queueUserFetch(meId, true);
            if (getToken()) void fetchOwnDecorations();
        }
    },

    stop() {
        active = false;
        if (fetchTimer !== undefined) {
            clearTimeout(fetchTimer);
            fetchTimer = undefined;
        }
        fetchQueue.clear();
        fetchedAt.clear();
        presets = [];
        ownDecorations = [];
        selectedDecoration = null;
        selectedHash = "";
        cdnUrl = DEFAULT_CDN_URL;
        clientId = DEFAULT_CLIENT_ID;
        removeUserContext?.();
        removeUserContext = null;
    },

    gateway: {
        READY() {
            const meId = stores.me()?.id;
            if (meId) {
                ownDecorations = [];
                selectedDecoration = null;
                queueUserFetch(meId, true);
                if (getToken()) void fetchOwnDecorations();
            }
        },
        MESSAGE_CREATE(data) {
            if (data?.author?.id) queueUserFetch(String(data.author.id));
        },
        MESSAGE_UPDATE(data) {
            if (data?.author?.id) queueUserFetch(String(data.author.id));
        },
        GUILD_MEMBER_ADD(data) {
            if (data?.user?.id) queueUserFetch(String(data.user.id));
        },
        USER_UPDATE(data) {
            if (data?.id) queueUserFetch(String(data.id));
        },
    },

    commands: [
        {
            name: "decor",
            description: "Look up or manage Decor custom avatar decorations",
            usage: "/decor [userId | presets | mine | equip <hash> | remove | delete <hash> | logout]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "presets") {
                    void loadPresets().then(() => {
                        const summary = presets.slice(0, 12).map(p => `• ${p.name} (${(p.decorations ?? []).length})`).join("\n");
                        messages.sendBotMessage(ctx.channelId, presets.length ? `Decor presets (${presets.length}):\n${summary}` : "No Decor presets loaded.");
                    });
                    return { cancel: true };
                }
                if (sub === "mine") {
                    if (!getToken()) {
                        messages.sendBotMessage(ctx.channelId, "Set your Decor Bearer token in Decor settings first.");
                        return { cancel: true };
                    }
                    void fetchOwnDecorations().then(() => {
                        if (!ownDecorations.length) {
                            messages.sendBotMessage(ctx.channelId, "You have no custom Decor decorations.");
                            return;
                        }
                        const lines = ownDecorations.map(d => `• ${d.alt || d.hash} (${d.hash})${d.reviewed === false ? " [pending review]" : ""}`);
                        messages.sendBotMessage(ctx.channelId, `Your Decor decorations (${ownDecorations.length}):\n${lines.join("\n")}`);
                    });
                    return { cancel: true };
                }
                if (sub === "equip" && ctx.args[1]) {
                    void equipDecoration(ctx.args[1].trim());
                    return { cancel: true };
                }
                if (sub === "remove") {
                    void equipDecoration(null);
                    return { cancel: true };
                }
                if (sub === "delete" && ctx.args[1]) {
                    void deleteOwnDecoration(ctx.args[1].trim());
                    return { cancel: true };
                }
                if (sub === "logout") {
                    const meId = stores.me()?.id || "";
                    if (meId) {
                        delete authTokens[meId];
                        ownDecorations = [];
                        selectedDecoration = null;
                        void dataStore.set(AUTH_KEY, authTokens);
                    }
                    messages.sendBotMessage(ctx.channelId, "Logged out of Decor.");
                    return { cancel: true };
                }

                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /decor <userId>");
                    return { cancel: true };
                }
                const asset = userDecorations[userId];
                if (asset) {
                    const cdn = decorateUrl(asset, true);
                    messages.sendBotMessage(ctx.channelId, `Decor for ${userId}: ${cdn}`);
                    return { cancel: true };
                }
                void fetchDecorUsers([userId]).then(() => {
                    const found = userDecorations[userId];
                    messages.sendBotMessage(
                        ctx.channelId,
                        found ? `Decor for ${userId}: ${decorateUrl(found, true)}` : `No Decor decoration for ${userId}.`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
