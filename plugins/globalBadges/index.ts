const { OptionType, definePlugin, definePluginSettings, badges, dataStore, messages, native, stores, ui } = equicord;

const CACHE_KEY = "global-badges-cache";
const INVITE_LINK = "kwHCJPxp8t";
const REFRESH_MS = 1000 * 60 * 30;
const BLOCKED_MODS = new Set(["vencord", "equicord"]);

const SERVICE_MAP: Record<string, string> = {
    badgevault: "BadgeVault",
    nekocord: "Nekocord",
    reviewdb: "ReviewDB",
    aero: "Aero",
    aliucord: "Aliucord",
    raincord: "Raincord",
    velocity: "Velocity",
    enmity: "Enmity",
    paicord: "Paicord",
    bunny: "Bunny",
    goosemod: "GooseMod",
    replugged: "Replugged",
    betterdiscord: "BetterDiscord",
    vendroidenhanced: "VendroidEnhanced",
    revenge: "Revenge",
    record: "ReCord",
    vencord: "Vencord",
    equicord: "Equicord",
};

const BADGE_OPTIONS = [
    { label: "BadgeVault", value: "showCustom", mod: "badgevault" },
    { label: "Nekocord", value: "showNekocord", mod: "nekocord" },
    { label: "ReviewDB", value: "showReviewDB", mod: "reviewdb" },
    { label: "Aero", value: "showAero", mod: "aero" },
    { label: "Aliucord", value: "showAliucord", mod: "aliucord" },
    { label: "Raincord", value: "showRaincord", mod: "raincord" },
    { label: "Velocity", value: "showVelocity", mod: "velocity" },
    { label: "Enmity", value: "showEnmity", mod: "enmity" },
    { label: "Paicord", value: "showPaicord", mod: "paicord" },
    { label: "Bunny", value: "showBunny", mod: "bunny" },
    { label: "GooseMod", value: "showGooseMod", mod: "goosemod" },
    { label: "Replugged", value: "showReplugged", mod: "replugged" },
    { label: "BetterDiscord", value: "showBetterDiscord", mod: "betterdiscord" },
    { label: "Vendroid Enhanced", value: "showVendroidEnhanced", mod: "vendroidenhanced" },
    { label: "Revenge", value: "showRevenge", mod: "revenge" },
    { label: "ReCord", value: "showReCord", mod: "record" },
] as const;

type ShowModKey = typeof BADGE_OPTIONS[number]["value"];

interface RemoteBadge {
    tooltip?: string;
    badge?: string;
    mod?: string;
    source?: string;
    rarity?: string;
}

const MOD_TO_SETTING: Record<string, ShowModKey> = Object.fromEntries(
    BADGE_OPTIONS.map(o => [o.mod, o.value]),
) as Record<string, ShowModKey>;

let active = false;
let loadedFromRemote = false;
let fetchGeneration = 0;
let intervalId: number | undefined;
let removeMenu: (() => void) | null = null;
const rawUsers = new Map<string, RemoteBadge[]>();
const badgeCache = new Map<string, RemoteBadge[]>();
const registeredCleanups: (() => void)[] = [];

function clearRegisteredBadges() {
    while (registeredCleanups.length) registeredCleanups.pop()?.();
}

function isModEnabled(mod: string | undefined, fromRemote: boolean): boolean {
    if (!mod) return !fromRemote;
    const normalized = mod.toLowerCase();
    if (fromRemote && BLOCKED_MODS.has(normalized)) return false;
    const settingKey = MOD_TO_SETTING[normalized];
    if (settingKey && !settings.store[settingKey]) return false;
    return true;
}

function formatBadgeDescription(badge: RemoteBadge): string {
    const tooltip = badge.tooltip?.trim();
    const source = badge.source?.trim();
    if (tooltip && source && !tooltip.toLowerCase().includes(source.toLowerCase())) {
        return `${tooltip} (${source})`;
    }
    return tooltip || source || badge.mod || "Global Badge";
}

function rebuildRegisteredBadges(fromRemote: boolean) {
    clearRegisteredBadges();
    badgeCache.clear();
    for (const [userId, entries] of rawUsers.entries()) {
        const filtered = entries
            .filter(b => b?.badge && isModEnabled(b.mod, fromRemote))
            .map(b => ({
                ...b,
                source: b.source ?? (b.mod ? SERVICE_MAP[b.mod.toLowerCase()] : undefined),
            }));
        if (!filtered.length) continue;
        badgeCache.set(userId, filtered);
        filtered.forEach((b, idx) => {
            registeredCleanups.push(
                badges.add({
                    id: `global-badge-${userId}-${idx}`,
                    description: formatBadgeDescription(b),
                    iconSrc: b.badge,
                    userIds: [userId],
                    position: badges.BadgePosition.START,
                }),
            );
        });
    }
}

async function loadBadges(notify = false): Promise<boolean> {
    const rawUrl = (settings.store.apiUrl || "https://badges.equicord.org/").trim();
    if (!rawUrl || !rawUrl.startsWith("https://") || !URL.canParse(rawUrl)) {
        if (notify && active) {
            native.showToast?.("GlobalBadges API URL must be a valid https:// URL.", "danger");
        }
        return false;
    }

    const generation = ++fetchGeneration;
    const url = rawUrl.endsWith("/") ? `${rawUrl}users` : `${rawUrl}/users`;
    try {
        const res = await fetch(url);
        if (!active || generation !== fetchGeneration || !res.ok) return false;
        const parsed = await res.json<{ users?: Record<string, RemoteBadge[]>; }>();
        if (!active || generation !== fetchGeneration || !parsed?.users || typeof parsed.users !== "object") return false;

        rawUsers.clear();
        for (const [uid, list] of Object.entries(parsed.users)) {
            if (Array.isArray(list) && list.length) {
                rawUsers.set(uid, list);
            }
        }
        loadedFromRemote = true;
        rebuildRegisteredBadges(true);
        await dataStore.set(CACHE_KEY, Object.fromEntries(badgeCache));
        if (notify && active && generation === fetchGeneration) {
            native.showToast?.("Successfully refetched global badges!", "success");
        }
        return true;
    } catch {
        if (notify && active && generation === fetchGeneration) {
            native.showToast?.("Failed to fetch global badges.", "danger");
        }
        return false;
    }
}

const settings = definePluginSettings({
    apiUrl: {
        type: OptionType.STRING,
        description: "API to use",
        default: "https://badges.equicord.org/",
        restartNeeded: false,
        onChange() {
            if (active) void loadBadges();
        },
    },
    apiUrlPermission: {
        type: OptionType.COMPONENT,
        description: "GlobalBadges API endpoint notice",
        render(): Equicord.UiNode {
            const url = (settings.store.apiUrl || "https://badges.equicord.org/").trim();
            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "notice",
                        icon: "icons/CircleInformation.svg",
                        color: "info",
                        text: `GlobalBadges queries ${url.replace(/\/+$/, "")}/users for cross-client mod badges.`,
                    },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "button",
                                id: "refetch-global-badges",
                                label: "Refetch Global Badges",
                                icon: "icons/Refresh.svg",
                                variant: "secondary",
                                action: "refetch",
                                disabled: !active,
                            },
                            {
                                type: "button",
                                id: "join-global-badges-server",
                                label: "Join GlobalBadges Server",
                                icon: "icons/LinkExternalSmall.svg",
                                variant: "secondary",
                                action: "invite",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "refetch" && active) {
                void loadBadges(true);
            } else if (action === "invite") {
                native.openExternal?.(`https://discord.gg/${INVITE_LINK}`);
            }
        },
    },
    showClientMods: {
        type: OptionType.COMPONENT,
        description: "Specific Client Mods",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Specific Client Mods", description: "Choose which client mod badges to display." },
                    ...BADGE_OPTIONS.map(opt => ({
                        type: "switch" as const,
                        id: opt.value,
                        label: opt.label,
                        value: Boolean(settings.store[opt.value]),
                        action: opt.value,
                    })),
                ],
            };
        },
        onAction(action: string, value?: string) {
            const opt = BADGE_OPTIONS.find(o => o.value === action);
            if (!opt) return;
            settings.store[opt.value] = value === "true";
            if (active) {
                rebuildRegisteredBadges(loadedFromRemote);
                void loadBadges();
            }
        },
    },
    showCustom: { type: OptionType.BOOLEAN, description: "Show Custom Badges", default: true, restartNeeded: false, hidden: true },
    showNekocord: { type: OptionType.BOOLEAN, description: "Show Nekocord Badges", default: true, restartNeeded: false, hidden: true },
    showReviewDB: { type: OptionType.BOOLEAN, description: "Show ReviewDB Badges", default: true, restartNeeded: false, hidden: true },
    showAero: { type: OptionType.BOOLEAN, description: "Show Aero Badges", default: true, restartNeeded: false, hidden: true },
    showAliucord: { type: OptionType.BOOLEAN, description: "Show Aliucord Badges", default: true, restartNeeded: false, hidden: true },
    showRaincord: { type: OptionType.BOOLEAN, description: "Show Raincord Badges", default: true, restartNeeded: false, hidden: true },
    showVelocity: { type: OptionType.BOOLEAN, description: "Show Velocity Badges", default: true, restartNeeded: false, hidden: true },
    showEnmity: { type: OptionType.BOOLEAN, description: "Show Enmity Badges", default: true, restartNeeded: false, hidden: true },
    showPaicord: { type: OptionType.BOOLEAN, description: "Show Paicord Badges", default: true, restartNeeded: false, hidden: true },
    showBunny: { type: OptionType.BOOLEAN, description: "Show Bunny Badges", default: true, restartNeeded: false, hidden: true },
    showGooseMod: { type: OptionType.BOOLEAN, description: "Show GooseMod Badges", default: true, restartNeeded: false, hidden: true },
    showReplugged: { type: OptionType.BOOLEAN, description: "Show Replugged Badges", default: true, restartNeeded: false, hidden: true },
    showBetterDiscord: { type: OptionType.BOOLEAN, description: "Show BetterDiscord Badges", default: true, restartNeeded: false, hidden: true },
    showVendroidEnhanced: { type: OptionType.BOOLEAN, description: "Show Vendroid Enhanced Badges", default: true, restartNeeded: false, hidden: true },
    showRevenge: { type: OptionType.BOOLEAN, description: "Show Revenge Badges", default: true, restartNeeded: false, hidden: true },
    showReCord: { type: OptionType.BOOLEAN, description: "Show ReCord Badges", default: true, restartNeeded: false, hidden: true },
});

definePlugin({
    name: "GlobalBadges",
    description: "Adds global badges from other client mods",
    tags: ["Appearance"],
    authors: [
        { name: "HypedDomi", id: "354191516979429376" },
        { name: "wolfieeeeeeee", id: "347096063569559553" },
        { name: "thororen", id: "848339671629299742" },
        { name: "August (auggeeo)", id: "594864203102158859" },
    ],
    settings,

    async start() {
        active = true;
        loadedFromRemote = false;
        removeMenu = ui.contextMenus.add("user-context", {
            id: "vc-global-badges-view",
            label: "View Global Badges",
            icon: "icons/CircleInformation.svg",
            onClick(event) {
                const userId = event.userId || "";
                if (!userId) {
                    native.showToast?.("No user selected.", "warning");
                    return;
                }
                const list = badgeCache.get(userId) ?? [];
                if (!list.length) {
                    native.showToast?.("No GlobalBadges found for this user.", "info");
                    return;
                }
                const user = stores.user(userId);
                const displayName = user?.global_name || user?.username || userId;
                ui.modals.alert(
                    `GlobalBadges · ${displayName}`,
                    list.map(b => `• ${formatBadgeDescription(b)}`).join("\n"),
                );
            },
        });

        const saved = await dataStore.get<Record<string, RemoteBadge[]>>(CACHE_KEY);
        if (!active) return;
        if (saved && typeof saved === "object") {
            rawUsers.clear();
            for (const [uid, list] of Object.entries(saved)) {
                if (Array.isArray(list)) rawUsers.set(uid, list);
            }
            rebuildRegisteredBadges(false);
        }
        clearInterval(intervalId);
        intervalId = setInterval(() => {
            if (active) void loadBadges();
        }, REFRESH_MS);
        void loadBadges();
    },

    stop() {
        active = false;
        loadedFromRemote = false;
        fetchGeneration++;
        clearInterval(intervalId);
        intervalId = undefined;
        removeMenu?.();
        removeMenu = null;
        clearRegisteredBadges();
        badgeCache.clear();
        rawUsers.clear();
    },

    commands: [
        {
            name: "globalbadges",
            description: "Look up cached or remote GlobalBadges for a user (or 'refresh' to refetch)",
            usage: "/globalbadges [userId|refresh]",
            execute(ctx) {
                const arg = ctx.args[0]?.trim() || "";
                if (arg.toLowerCase() === "refresh") {
                    void loadBadges(true).then(ok => {
                        if (!active) return;
                        messages.sendBotMessage(
                            ctx.channelId,
                            ok ? `Refetched GlobalBadges (${badgeCache.size} users cached).` : "Failed to refetch GlobalBadges.",
                        );
                    });
                    return { cancel: true };
                }
                const userId = arg.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /globalbadges <userId|refresh>");
                    return { cancel: true };
                }
                const cached = badgeCache.get(userId);
                if (cached) {
                    const labels = cached.map(formatBadgeDescription);
                    messages.sendBotMessage(
                        ctx.channelId,
                        labels.length ? `GlobalBadges for ${userId}: ${labels.join(", ")}` : `No GlobalBadges for ${userId}.`,
                    );
                    return { cancel: true };
                }
                void loadBadges().then(() => {
                    if (!active) return;
                    const list = badgeCache.get(userId) ?? [];
                    const labels = list.map(formatBadgeDescription);
                    messages.sendBotMessage(
                        ctx.channelId,
                        labels.length ? `GlobalBadges for ${userId}: ${labels.join(", ")}` : `No GlobalBadges found for ${userId}.`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
