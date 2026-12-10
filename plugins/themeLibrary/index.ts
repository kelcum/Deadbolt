const {
    OptionType,
    definePlugin,
    definePluginSettings,
    dataStore,
    native,
    messages,
    notifications,
    stores,
    styles,
    ui,
    log,
} = equicord;

const TOKEN_KEY = "ThemeLibrary_uniqueToken";
const API_URL = "https://themes.equicord.org/api";
const OAUTH_URL =
    "https://discord.com/oauth2/authorize?client_id=1464006702125940736&response_type=code&redirect_uri=https%3A%2F%2Fthemes.equicord.org%2Fapi%2Fuser%2Fauth&scope=identify+connections";
const REMOVAL_URL =
    "https://github.com/Faf4a/plugins/issues/new?labels=removal&projects=&template=request_removal.yml&title=Theme+Removal";

interface ThemeAuthor {
    github_name?: string;
    discord_name?: string;
    discord_snowflake?: string;
}

interface ThemeEntry {
    id: string;
    name: string;
    content?: string;
    type?: string;
    description?: string;
    version?: string;
    author?: ThemeAuthor | ThemeAuthor[];
    likes?: number;
    tags?: string[];
    thumbnail_url?: string;
    release_date?: string;
    last_updated?: string;
    guild?: {
        name?: string;
        snowflake?: string;
        invite_link?: string;
    };
    source?: string;
    requiresThemeAttributes?: boolean;
}

interface ThemeLikeEntry {
    themeId: number | string;
    likes: number;
    hasLiked?: boolean;
}

interface ThemeLikeProps {
    status?: number;
    likes?: ThemeLikeEntry[];
}

type FilterStatus = "all" | "theme" | "snippet" | "liked" | "dark" | "light" | "enabled" | "disabled";

const FILTER_OPTIONS = [
    { label: "Show All", value: "all" },
    { label: "Show Themes", value: "theme" },
    { label: "Show Snippets", value: "snippet" },
    { label: "Show Most Liked", value: "liked" },
    { label: "Show Dark", value: "dark" },
    { label: "Show Light", value: "light" },
    { label: "Show Enabled", value: "enabled" },
    { label: "Show Disabled", value: "disabled" },
] as const;

let running = false;
let cachedThemes: ThemeEntry[] = [];
let cachedLikes: ThemeLikeProps | null = null;
let loadingThemes = false;
let loadError: string | null = null;
let searchQuery = "";
let filterStatus: FilterStatus = "all";
let selectedInfoId: string | null = null;
let tokenInput = "";
let likeDebounce = false;

function formatAuthors(author?: ThemeAuthor | ThemeAuthor[]): string {
    if (!author) return "unknown";
    if (Array.isArray(author)) {
        const names = author.map(a => a?.discord_name).filter(Boolean);
        return names.length ? names.join(", ") : "unknown";
    }
    return author.discord_name || "unknown";
}

function themeFileName(name: string): string {
    return `${name.replace(/[/\\:*?"<>|]/g, "_")}.theme.css`;
}

function decodeBase64(b64?: string): string {
    if (!b64) return "";
    try {
        const binary = atob(b64);
        const bytes = new Uint8Array(binary.length);
        for (let i = 0; i < binary.length; i++) {
            bytes[i] = binary.charCodeAt(i);
        }
        return new TextDecoder("utf-8").decode(bytes);
    } catch {
        return "";
    }
}

function openSafeExternalUrl(raw: string): void {
    const trimmed = raw.trim();
    if (!trimmed) return;
    let validUrl: string;
    try {
        const parsed = new URL(trimmed);
        if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
            native.showToast?.("ThemeLibrary: blocked non-HTTP(S) external URL.", "warning");
            return;
        }
        validUrl = parsed.toString();
    } catch {
        native.showToast?.("ThemeLibrary: invalid external URL.", "warning");
        return;
    }
    try {
        native.openExternal?.(validUrl);
    } catch {
        native.showToast?.("ThemeLibrary: failed to open external URL.", "danger");
    }
}

function parseThemeMetadata(theme: ThemeEntry): {
    source: string;
    donate: string;
    version: string;
    invite: string;
    rawCss: string;
} {
    const rawCss = decodeBase64(theme.content);
    const metadata = rawCss.match(/\/\*\*[\s\S]*?\*\//g)?.[0] ?? "";
    const source = metadata.match(/@source\s+(.+)/)?.[1]?.trim() ?? "";
    const donate = metadata.match(/@donate\s+(.+)/)?.[1]?.trim() ?? "";
    const version = metadata.match(/@version\s+(.+)/)?.[1]?.trim() ?? (theme.version ?? "");
    const invite = metadata.match(/@invite\s+(.+)/)?.[1]?.trim() ?? "";
    return { source, donate, version, invite, rawCss };
}

async function themeRequest(path: string, init: Equicord.FetchInit = {}): Promise<Equicord.FetchResponse> {
    return fetch(API_URL + path, init);
}

async function fetchAllThemes(): Promise<ThemeEntry[]> {
    const res = await themeRequest("/themes");
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    const list: ThemeEntry[] = Array.isArray(data)
        ? data
        : data && typeof data === "object"
            ? Object.values(data)
            : [];
    for (const theme of list) {
        if (!theme.source && theme.id) {
            theme.source = `${API_URL}/${theme.id}`;
        }
    }
    return list.sort((a, b) => {
        const ta = a.release_date ? Date.parse(a.release_date) : 0;
        const tb = b.release_date ? Date.parse(b.release_date) : 0;
        return (Number.isFinite(tb) ? tb : 0) - (Number.isFinite(ta) ? ta : 0);
    });
}

async function fetchLikes(): Promise<ThemeLikeProps | null> {
    try {
        const token = await dataStore.get<string>(TOKEN_KEY);
        const headers: Record<string, string> = {};
        if (token) headers.Authorization = `Bearer ${token}`;
        const res = await themeRequest("/likes/get", { headers });
        if (!res.ok) return null;
        return await res.json();
    } catch (err) {
        log.warn("ThemeLibrary: failed to fetch likes", err);
        return null;
    }
}

async function refreshLibrary(): Promise<void> {
    if (loadingThemes) return;
    loadingThemes = true;
    loadError = null;
    try {
        const [themes, likes] = await Promise.all([fetchAllThemes(), fetchLikes()]);
        if (!running) return;
        cachedThemes = themes;
        cachedLikes = likes;
    } catch (err) {
        if (!running) return;
        loadError = err instanceof Error ? err.message : String(err);
        log.error("ThemeLibrary: failed to fetch themes", err);
    } finally {
        loadingThemes = false;
    }
}

async function getAuthorization(): Promise<string | false> {
    const uniqueToken = await dataStore.get<string>(TOKEN_KEY);
    if (!uniqueToken) return false;
    try {
        const res = await themeRequest("/user/findUserByToken", {
            headers: {
                "Content-Type": "application/json",
                Authorization: `Bearer ${uniqueToken}`,
            },
        });
        if (res.status === 400 || res.status === 500) return false;
        return uniqueToken;
    } catch {
        return uniqueToken;
    }
}

async function saveToken(rawToken: string): Promise<void> {
    const trimmed = rawToken.trim();
    if (!trimmed) {
        native.showToast?.("Enter a ThemeLibrary token first.", "warning");
        return;
    }
    await dataStore.set(TOKEN_KEY, trimmed);
    tokenInput = "";
    const valid = await getAuthorization();
    if (valid) {
        notifications.show({
            title: "ThemeLibrary",
            body: "Successfully authorized with ThemeLibrary!",
        });
        cachedLikes = await fetchLikes();
    } else {
        native.showToast?.("Saved token, but verification failed. Check that the token is valid.", "warning");
    }
}

async function copyToken(): Promise<void> {
    const token = await dataStore.get<string>(TOKEN_KEY);
    if (!token) {
        native.showToast?.("No token to copy, try authorizing first!", "critical");
        return;
    }
    native.copyToClipboard?.(String(token));
    native.showToast?.("Copied to Clipboard!", "success");
}

async function deauthorizeUser(): Promise<void> {
    const token = await dataStore.get<string>(TOKEN_KEY);
    if (!token) {
        native.showToast?.("No uniqueToken present, try authorizing first!", "critical");
        return;
    }
    try {
        const userId = stores.me()?.id;
        const res = await themeRequest("/user/revoke", {
            method: "DELETE",
            headers: {
                "Content-Type": "application/json",
                Authorization: `Bearer ${token}`,
            },
            body: JSON.stringify({ userId }),
        });
        await dataStore.del(TOKEN_KEY);
        if (res.ok) {
            notifications.show({
                title: "ThemeLibrary",
                body: "Successfully deauthorized from ThemeLibrary!",
            });
        } else {
            native.showToast?.("Deauthorized ThemeLibrary locally.", "warning");
        }
    } catch {
        try {
            await dataStore.del(TOKEN_KEY);
            native.showToast?.("Deauthorized ThemeLibrary locally.", "warning");
        } catch {
            notifications.show({
                title: "ThemeLibrary",
                body: "Failed to deauthorize, check console",
            });
        }
    }
}

function getLikeState(theme: ThemeEntry): { count: number; hasLiked: boolean; } {
    const entry = cachedLikes?.likes?.find(l => String(l.themeId) === String(theme.id));
    if (entry) {
        return { count: entry.likes ?? theme.likes ?? 0, hasLiked: Boolean(entry.hasLiked) };
    }
    return { count: theme.likes ?? 0, hasLiked: false };
}

async function toggleLike(theme: ThemeEntry): Promise<string> {
    const auth = await getAuthorization();
    if (!auth) {
        openSafeExternalUrl(OAUTH_URL);
        native.showToast?.("Authorize with ThemeLibrary first to like themes.", "warning");
        return "Not authorized with ThemeLibrary.";
    }
    if (likeDebounce) return "Please wait...";
    likeDebounce = true;
    try {
        const { hasLiked } = getLikeState(theme);
        const endpoint = hasLiked ? "/likes/remove" : "/likes/add";
        const res = await themeRequest(endpoint, {
            method: "POST",
            headers: {
                "Content-Type": "application/json",
                Authorization: `Bearer ${auth}`,
            },
            body: JSON.stringify({ themeId: theme.id }),
        });
        if (!res.ok) {
            native.showToast?.(`Could not update likes (HTTP ${res.status}).`, "critical");
            return `Failed to update likes (HTTP ${res.status}).`;
        }
        cachedLikes = await fetchLikes();
        const msg = hasLiked ? `Unliked ${theme.name}` : `Liked ${theme.name}`;
        native.showToast?.(msg, "success");
        return msg;
    } catch (err) {
        log.error("ThemeLibrary: failed to toggle like", err);
        native.showToast?.("Failed to update likes.", "critical");
        return "Failed to update likes.";
    } finally {
        likeDebounce = false;
    }
}

function isThemeInstalled(theme: ThemeEntry, installedSet?: Set<string>): boolean {
    const file = themeFileName(theme.name);
    if (installedSet) return installedSet.has(file);
    return styles.listThemes().includes(file);
}

async function downloadAndInstallTheme(theme: ThemeEntry, checkOverwrite = false): Promise<boolean> {
    const file = themeFileName(theme.name);
    const exists = styles.listThemes().includes(file);
    if (checkOverwrite && exists) {
        ui.modals.confirm({
            title: "Conflict!",
            body: `A theme with the same name (${file}) already exists in your themes directory! Do you want to overwrite it?`,
            confirmText: "Overwrite",
            onConfirm() {
                void downloadAndInstallTheme(theme, false);
            },
        });
        return false;
    }
    try {
        const dl = await themeRequest(`/download/${encodeURIComponent(theme.id)}`);
        if (!dl.ok) {
            native.showToast?.(`Failed to download ${theme.name}! (HTTP ${dl.status})`, "critical");
            return false;
        }
        const css = await dl.text();
        styles.writeTheme(file, css);
        if (theme.requiresThemeAttributes) {
            native.showToast?.(`Downloaded ${theme.name}! Note: requires ThemeAttributes plugin.`, "warning");
        } else {
            native.showToast?.(`Downloaded ${theme.name}!`, "success");
        }
        return true;
    } catch (err) {
        log.error("ThemeLibrary: failed to download theme", err);
        native.showToast?.(`Failed to download ${theme.name}! (check console)`, "critical");
        return false;
    }
}

function removeInstalledTheme(theme: ThemeEntry): boolean {
    const file = themeFileName(theme.name);
    try {
        styles.deleteTheme(file);
        native.showToast?.(`Removed ${theme.name}.`, "info");
        return true;
    } catch {
        native.showToast?.(`Failed to remove ${theme.name}.`, "critical");
        return false;
    }
}

function openThemeSource(theme: ThemeEntry): void {
    const { source } = parseThemeMetadata(theme);
    openSafeExternalUrl(source || `${API_URL}/${theme.id}`);
}

function getFilteredThemes(installedSet: Set<string>): ThemeEntry[] {
    const q = searchQuery.trim().toLowerCase();
    const list = [...cachedThemes];
    if (filterStatus === "liked") {
        list.sort((a, b) => getLikeState(b).count - getLikeState(a).count);
        return q ? list.filter(t => (t.name ?? "").toLowerCase().includes(q)) : list;
    }
    list.sort((a, b) => {
        const ta = a.release_date ? Date.parse(a.release_date) : 0;
        const tb = b.release_date ? Date.parse(b.release_date) : 0;
        return (Number.isFinite(tb) ? tb : 0) - (Number.isFinite(ta) ? ta : 0);
    });
    return list.filter(theme => {
        const installed = isThemeInstalled(theme, installedSet);
        const tags = new Set((theme.tags ?? []).map(t => String(t).toLowerCase()));
        if (filterStatus === "enabled" && !installed) return false;
        if (filterStatus === "disabled" && installed) return false;
        if (filterStatus === "theme" && !tags.has("theme") && theme.type !== "theme") return false;
        if (filterStatus === "snippet" && !tags.has("snippet") && theme.type !== "snippet") return false;
        if (filterStatus === "dark" && !tags.has("dark")) return false;
        if (filterStatus === "light" && !tags.has("light")) return false;
        if (!q) return true;
        return (
            (theme.name ?? "").toLowerCase().includes(q)
            || (theme.description ?? "").toLowerCase().includes(q)
            || formatAuthors(theme.author).toLowerCase().includes(q)
            || tags.has(q)
        );
    });
}

function renderThemeCard(theme: ThemeEntry, installed: boolean): Equicord.UiNode {
    const like = getLikeState(theme);
    const tagsText = Array.isArray(theme.tags) && theme.tags.length ? theme.tags.join(" · ") : "";
    const meta = selectedInfoId === theme.id ? parseThemeMetadata(theme) : null;

    const cardChildren: Equicord.UiNode[] = [
        {
            type: "row",
            gap: 8,
            justify: "between",
            children: [
                { type: "text", text: theme.name || "Untitled", size: 14, weight: 700, color: "text" },
                { type: "text", text: `by ${formatAuthors(theme.author)}`, size: 12, color: "muted" },
            ],
        },
    ];
    if (theme.description) {
        cardChildren.push({ type: "text", text: theme.description, size: 12, color: "muted" });
    }
    if (tagsText) {
        cardChildren.push({ type: "text", text: tagsText, size: 11, color: "muted" });
    }
    if (theme.requiresThemeAttributes) {
        cardChildren.push({
            type: "notice",
            icon: "icons/Warning.svg",
            color: "warn",
            text: "This theme requires the ThemeAttributes plugin to work properly.",
        });
    }

    cardChildren.push({
        type: "row",
        gap: 6,
        wrap: true,
        children: [
            {
                type: "button",
                id: `tl-toggle-${theme.id}`,
                label: installed ? "Remove Theme" : "Add Theme",
                icon: installed ? "icons/Trash.svg" : "icons/Download.svg",
                variant: installed ? "danger" : "positive",
                size: "small",
                action: `${installed ? "remove-theme" : "add-theme"}:${theme.id}`,
            },
            {
                type: "button",
                id: `tl-info-${theme.id}`,
                label: selectedInfoId === theme.id ? "Hide Info" : "Theme Info",
                icon: "icons/CircleInformation.svg",
                variant: "secondary",
                size: "small",
                action: `info:${theme.id}`,
            },
            {
                type: "button",
                id: `tl-like-${theme.id}`,
                label: String(like.count),
                icon: like.hasLiked ? "icons/Heart.svg" : "icons/HeartOutline.svg",
                color: like.hasLiked ? "danger" : "default",
                variant: "secondary",
                size: "small",
                action: `like:${theme.id}`,
            },
            {
                type: "button",
                id: `tl-source-${theme.id}`,
                label: "View Source",
                icon: "icons/LinkExternalSmall.svg",
                variant: "secondary",
                size: "small",
                action: `source:${theme.id}`,
            },
        ],
    });

    if (meta) {
        const infoLines: string[] = [
            `Authors: ${formatAuthors(theme.author)}`,
            `Likes: ${like.count === 0 ? `Nobody liked this ${theme.type || "theme"} yet.` : `${like.count} users liked this ${theme.type || "theme"}!`}`,
        ];
        if (meta.version) infoLines.push(`Version: ${meta.version}`);
        if (theme.last_updated) infoLines.push(`Last updated: ${theme.last_updated}`);
        if (theme.guild?.name) infoLines.push(`Support server: ${theme.guild.name}`);
        cardChildren.push({ type: "divider" });
        cardChildren.push({ type: "text", text: infoLines.join("\n"), size: 12, color: "text" });
        const detailBtns: Equicord.UiNode[] = [
            {
                type: "button",
                id: `tl-dl-${theme.id}`,
                label: "Download",
                icon: "icons/Download.svg",
                variant: "primary",
                size: "small",
                action: `download:${theme.id}`,
            },
        ];
        if (meta.rawCss) {
            detailBtns.push({
                type: "button",
                id: `tl-copy-src-${theme.id}`,
                label: "Copy Source",
                icon: "icons/Copy.svg",
                variant: "secondary",
                size: "small",
                action: `copy-source:${theme.id}`,
            });
        }
        if (meta.donate) {
            detailBtns.push({
                type: "button",
                id: `tl-donate-${theme.id}`,
                label: "Donate",
                icon: "icons/Heart.svg",
                variant: "secondary",
                size: "small",
                action: `donate:${theme.id}`,
            });
        }
        const inviteLink = theme.guild?.invite_link || (meta.invite ? `https://discord.gg/${meta.invite}` : "");
        if (inviteLink) {
            detailBtns.push({
                type: "button",
                id: `tl-invite-${theme.id}`,
                label: "Join Discord Server",
                icon: "icons/LinkExternalSmall.svg",
                variant: "secondary",
                size: "small",
                action: `invite:${theme.id}`,
            });
        }
        cardChildren.push({ type: "row", gap: 6, wrap: true, children: detailBtns });
    }

    return { type: "card", gap: 6, padding: 10, bordered: true, children: cardChildren };
}

const settings = definePluginSettings({
    hideWarningCard: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Hide the warning card displayed at the top of the theme library tab",
        restartNeeded: false,
    },
    buttons: {
        type: OptionType.COMPONENT,
        description: "ThemeLibrary Buttons",
        render(): Equicord.UiNode {
            const installedSet = new Set(styles.listThemes());
            const filtered = getFilteredThemes(installedSet);
            const children: Equicord.UiNode[] = [];

            if (!settings.store.hideWarningCard) {
                children.push({
                    type: "card",
                    gap: 6,
                    padding: 10,
                    bordered: true,
                    children: [
                        {
                            type: "notice",
                            icon: "icons/Warning.svg",
                            color: "warn",
                            text: "Want your theme removed? All Theme Authors are given credit in the theme info, no source has been modified. Open a GitHub issue to request permanent removal.",
                        },
                        {
                            type: "row",
                            gap: 8,
                            children: [
                                {
                                    type: "button",
                                    id: "tl-hide-warning",
                                    label: "Hide",
                                    variant: "danger",
                                    size: "small",
                                    action: "hide-warning",
                                },
                            ],
                        },
                    ],
                });
            }

            children.push(
                { type: "heading", title: "ThemeLibrary Auth" },
                {
                    type: "row",
                    gap: 8,
                    wrap: true,
                    children: [
                        { type: "button", id: "tl-auth", label: "Authorize with ThemeLibrary", icon: "icons/Key.svg", variant: "primary", action: "authorize" },
                        { type: "button", id: "tl-copy", label: "Copy ThemeLibrary Token", icon: "icons/Copy.svg", variant: "secondary", action: "copy-token" },
                        { type: "button", id: "tl-deauth", label: "Deauthorize ThemeLibrary", icon: "icons/Trash.svg", variant: "danger", action: "deauth" },
                    ],
                },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        {
                            type: "input",
                            id: "tl-token-input",
                            value: tokenInput,
                            placeholder: "Paste ThemeLibrary token to save...",
                            action: "token-input",
                        },
                        {
                            type: "button",
                            id: "tl-save-token",
                            label: "Save Token",
                            icon: "icons/Key.svg",
                            variant: "secondary",
                            size: "small",
                            action: "save-token",
                        },
                    ],
                },
                {
                    type: "heading",
                    title: "Theme Removal",
                    description: "All Theme Authors are given credit in the theme info, no source has been modified, if you wish your theme to be removed anyway, open an Issue by clicking below.",
                },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "button", id: "tl-removal", label: "Request Theme Removal", icon: "icons/LinkExternalSmall.svg", variant: "secondary", action: "request-removal" },
                    ],
                },
                { type: "divider" },
                {
                    type: "row",
                    gap: 8,
                    justify: "between",
                    children: [
                        {
                            type: "heading",
                            title: "Theme Library Browser",
                            description: cachedThemes.length
                                ? `${filtered.length} of ${cachedThemes.length} themes shown (${installedSet.size} installed locally).`
                                : "Browse, like, and install themes from themes.equicord.org.",
                        },
                        {
                            type: "button",
                            id: "tl-refresh",
                            label: loadingThemes ? "Loading..." : (cachedThemes.length ? "Refresh" : "Load Themes"),
                            icon: "icons/Refresh.svg",
                            variant: "primary",
                            size: "small",
                            disabled: loadingThemes,
                            action: "refresh",
                        },
                    ],
                },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        {
                            type: "input",
                            id: "tl-search",
                            value: searchQuery,
                            placeholder: "Search for a theme...",
                            action: "search",
                        },
                        {
                            type: "select",
                            id: "tl-filter",
                            value: filterStatus,
                            options: FILTER_OPTIONS,
                            action: "filter",
                        },
                    ],
                },
            );

            if (loadError) {
                children.push({
                    type: "notice",
                    icon: "icons/Warning.svg",
                    color: "danger",
                    text: `Failed to fetch themes: ${loadError}`,
                });
            } else if (cachedThemes.length > 0 && filtered.length === 0) {
                children.push({
                    type: "text",
                    text: "No theme found. Try narrowing your search down.",
                    size: 13,
                    color: "muted",
                });
            } else {
                for (const theme of filtered.slice(0, 12)) {
                    children.push(renderThemeCard(theme, isThemeInstalled(theme, installedSet)));
                }
            }

            return { type: "stack", gap: 10, children };
        },
        onAction(action: string, value?: string) {
            if (action === "authorize") {
                openSafeExternalUrl(OAUTH_URL);
            } else if (action === "copy-token") {
                void copyToken();
            } else if (action === "deauth") {
                void deauthorizeUser();
            } else if (action === "request-removal") {
                openSafeExternalUrl(REMOVAL_URL);
            } else if (action === "hide-warning") {
                settings.store.hideWarningCard = true;
            } else if (action === "token-input") {
                tokenInput = value ?? "";
            } else if (action === "save-token") {
                void saveToken(tokenInput);
            } else if (action === "refresh") {
                void refreshLibrary();
            } else if (action === "search") {
                searchQuery = value ?? "";
            } else if (action === "filter") {
                filterStatus = (value as FilterStatus) || "all";
            } else {
                const sep = action.indexOf(":");
                if (sep <= 0) return;
                const verb = action.slice(0, sep);
                const id = action.slice(sep + 1);
                const theme = cachedThemes.find(t => String(t.id) === id);
                if (!theme) return;
                if (verb === "add-theme") {
                    void downloadAndInstallTheme(theme, false);
                } else if (verb === "download") {
                    void downloadAndInstallTheme(theme, true);
                } else if (verb === "remove-theme") {
                    removeInstalledTheme(theme);
                } else if (verb === "info") {
                    selectedInfoId = selectedInfoId === theme.id ? null : theme.id;
                } else if (verb === "like") {
                    void toggleLike(theme);
                } else if (verb === "source") {
                    openThemeSource(theme);
                } else if (verb === "copy-source") {
                    const { rawCss } = parseThemeMetadata(theme);
                    if (rawCss) {
                        native.copyToClipboard?.(rawCss);
                        native.showToast?.("Copied to Clipboard", "success");
                    }
                } else if (verb === "donate") {
                    const { donate } = parseThemeMetadata(theme);
                    if (donate) openSafeExternalUrl(donate);
                } else if (verb === "invite") {
                    const { invite } = parseThemeMetadata(theme);
                    const url = theme.guild?.invite_link || (invite ? `https://discord.gg/${invite}` : "");
                    if (url) openSafeExternalUrl(url);
                }
            }
        },
    },
});

async function findThemeByTarget(target: string): Promise<ThemeEntry | undefined> {
    const list = cachedThemes.length ? cachedThemes : await fetchAllThemes();
    cachedThemes = list;
    const targetLower = target.toLowerCase();
    return list.find(
        t => String(t.id ?? "").toLowerCase() === targetLower
            || String(t.name ?? "").toLowerCase() === targetLower,
    );
}

definePlugin({
    name: "ThemeLibrary",
    description: "A library of themes for Vencord.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Fafa", id: "428188716641812481" }],
    settings,

    start() {
        running = true;
    },

    stop() {
        running = false;
        cachedThemes = [];
        cachedLikes = null;
        loadingThemes = false;
        loadError = null;
        searchQuery = "";
        filterStatus = "all";
        selectedInfoId = null;
        tokenInput = "";
        likeDebounce = false;
    },

    commands: [
        {
            name: "themelib",
            description: "Search, inspect, like, or install ThemeLibrary themes",
            usage: "/themelib [query | list | install <id|name> | remove <name> | info <id|name> | like <id|name> | token <token>]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                const lower = raw.toLowerCase();

                if (lower === "list") {
                    const local = styles.listThemes();
                    messages.sendBotMessage(
                        ctx.channelId,
                        local.length
                            ? `Installed themes:\n${local.map(t => `- ${t}`).join("\n")}`
                            : "No local themes installed.",
                    );
                    return { cancel: true };
                }

                if (lower.startsWith("token ")) {
                    const tok = raw.slice("token ".length).trim();
                    void saveToken(tok).then(() => {
                        messages.sendBotMessage(ctx.channelId, "ThemeLibrary token updated.");
                    });
                    return { cancel: true };
                }

                if (lower.startsWith("remove ")) {
                    const target = raw.slice("remove ".length).trim();
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /themelib remove <name>");
                        return { cancel: true };
                    }
                    const file = target.endsWith(".theme.css") ? target : themeFileName(target);
                    try {
                        styles.deleteTheme(file);
                        messages.sendBotMessage(ctx.channelId, `Removed theme **${file}**.`);
                    } catch {
                        messages.sendBotMessage(ctx.channelId, `Theme "${file}" could not be removed.`);
                    }
                    return { cancel: true };
                }

                if (lower.startsWith("install ")) {
                    const target = raw.slice("install ".length).trim();
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /themelib install <id-or-name>");
                        return { cancel: true };
                    }
                    void (async () => {
                        try {
                            const found = await findThemeByTarget(target);
                            if (!found?.id || !found?.name) {
                                messages.sendBotMessage(ctx.channelId, `Theme "${target}" not found in ThemeLibrary.`);
                                return;
                            }
                            const ok = await downloadAndInstallTheme(found, false);
                            if (ok) {
                                const note = found.requiresThemeAttributes ? " (requires ThemeAttributes)" : "";
                                messages.sendBotMessage(
                                    ctx.channelId,
                                    `Installed theme **${found.name}** (${themeFileName(found.name)})${note}.`,
                                );
                            } else {
                                messages.sendBotMessage(ctx.channelId, `Failed to download "${found.name}".`);
                            }
                        } catch {
                            messages.sendBotMessage(ctx.channelId, "Could not download theme from ThemeLibrary.");
                        }
                    })();
                    return { cancel: true };
                }

                if (lower.startsWith("info ")) {
                    const target = raw.slice("info ".length).trim();
                    void (async () => {
                        try {
                            const found = await findThemeByTarget(target);
                            if (!found) {
                                messages.sendBotMessage(ctx.channelId, `Theme "${target}" not found.`);
                                return;
                            }
                            const meta = parseThemeMetadata(found);
                            const like = getLikeState(found);
                            const lines = [
                                `**${found.name}** (id: \`${found.id}\`)`,
                                `Authors: ${formatAuthors(found.author)}`,
                                `Likes: ${like.count}`,
                            ];
                            if (meta.version) lines.push(`Version: ${meta.version}`);
                            if (found.tags?.length) lines.push(`Tags: ${found.tags.join(", ")}`);
                            if (found.description) lines.push(`Description: ${found.description}`);
                            if (meta.source || found.source) lines.push(`Source: ${meta.source || found.source}`);
                            if (found.requiresThemeAttributes) lines.push("Requires: ThemeAttributes plugin");
                            messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                        } catch {
                            messages.sendBotMessage(ctx.channelId, "Could not reach ThemeLibrary API.");
                        }
                    })();
                    return { cancel: true };
                }

                if (lower.startsWith("like ")) {
                    const target = raw.slice("like ".length).trim();
                    void (async () => {
                        try {
                            const found = await findThemeByTarget(target);
                            if (!found) {
                                messages.sendBotMessage(ctx.channelId, `Theme "${target}" not found.`);
                                return;
                            }
                            const result = await toggleLike(found);
                            messages.sendBotMessage(ctx.channelId, result);
                        } catch {
                            messages.sendBotMessage(ctx.channelId, "Could not reach ThemeLibrary API.");
                        }
                    })();
                    return { cancel: true };
                }

                void fetchAllThemes().then(items => {
                    cachedThemes = items;
                    const matches = items
                        .filter(t => !lower
                            || String(t.name ?? "").toLowerCase().includes(lower)
                            || String(t.description ?? "").toLowerCase().includes(lower)
                            || formatAuthors(t.author).toLowerCase().includes(lower)
                            || (Array.isArray(t.tags) && t.tags.some(tag => String(tag).toLowerCase().includes(lower))))
                        .slice(0, 8);
                    if (!matches.length) {
                        messages.sendBotMessage(ctx.channelId, `No themes matched "${raw}".`);
                        return;
                    }
                    const lines = matches.map(t => `- **${t.name || "Untitled"}** (id: \`${t.id ?? "?"}\`, ${t.likes ?? 0} likes) by ${formatAuthors(t.author)}`);
                    messages.sendBotMessage(ctx.channelId, `ThemeLibrary results:\n${lines.join("\n")}`);
                }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "Could not reach ThemeLibrary API.");
                });
                return { cancel: true };
            },
        },
    ],
});
