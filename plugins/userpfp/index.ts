const { OptionType, definePlugin, definePluginSettings, dataStore, messages, stores, ui, native } = equicord;

const DEFAULT_DB_URL = "https://userpfp.github.io/UserPFP/source/data.json";
const USERPFP_IMG_URL = "https://raw.githubusercontent.com/UserPFP/img";
const CUSTOM_KEY = "vencord-custom-avatars";
const CACHE_KEY = "userpfp-remote-cache";

const settings = definePluginSettings({
    overrideServerAvatars: {
        type: OptionType.BOOLEAN,
        description: "Override server avatars with custom avatars or the default user avatar if no custom avatar is set.",
        default: true,
        onChange(value) {
            if (running) ui.profileSections.update("userpfp-avatar", { overrideServerAvatars: value });
        },
    },
    preferNitro: {
        description: "Which avatar to use if both default animated (Nitro) pfp and UserPFP avatars are present",
        type: OptionType.SELECT,
        options: [
            { label: "UserPFP", value: false },
            { label: "Nitro", value: true, default: true },
        ],
        onChange(value) {
            if (running) ui.profileSections.update("userpfp-avatar", { preferNitro: value });
        },
    },
    databaseSource: {
        description: "URL to load database from",
        type: OptionType.STRING,
        default: DEFAULT_DB_URL,
        hidden: true,
    },
});

let remoteAvatars: Record<string, string> = {};
let customAvatars: Record<string, string> = {};
let removeProfileSection: (() => void) | null = null;
let removeUserContext: (() => void) | null = null;
let running = false;

function formatAvatarUrl(avatarUrl: string, animated = true): string {
    if (avatarUrl.startsWith("data:")) return avatarUrl;
    try {
        const res = new URL(avatarUrl);
        if (avatarUrl.startsWith(USERPFP_IMG_URL)) {
            res.searchParams.set("animated", animated ? "true" : "false");
            if (!animated) {
                res.pathname = res.pathname.replace(/\.gifv?/g, ".png");
            }
        }
        return res.toString();
    } catch {
        return avatarUrl;
    }
}

function resolveAvatar(userId: string): string | null {
    const discordAvatar = stores.user(userId)?.avatar;
    if (settings.store.preferNitro && typeof discordAvatar === "string" && discordAvatar.startsWith("a_")) {
        return `https://cdn.discordapp.com/avatars/${userId}/${discordAvatar}.gif`;
    }
    if (customAvatars[userId]) return formatAvatarUrl(customAvatars[userId], true);
    if (remoteAvatars[userId]) return formatAvatarUrl(remoteAvatars[userId], true);
    return null;
}

function openSetAvatarFlow(targetId: string): void {
    const user = stores.user(targetId);
    const displayName = user?.global_name || user?.username || targetId;
    const clip = (native.readClipboard?.() || "").trim();
    const hasClipUrl = /^(https?:\/\/\S+|data:image\/\S+)$/i.test(clip);

    if (hasClipUrl) {
        ui.modals.confirm({
            title: `Set Avatar — ${displayName}`,
            body: `Set clipboard image as local custom avatar for ${displayName}?\n${clip}\n\nNote: local avatars are only visible to you.`,
            confirmText: "Save Avatar",
            onConfirm() {
                customAvatars[targetId] = clip;
                void dataStore.set(CUSTOM_KEY, customAvatars);
                native.showToast?.(`UserPFP: set custom avatar for ${displayName}.`, "success");
            },
        });
        return;
    }

    if (customAvatars[targetId]) {
        ui.modals.confirm({
            title: `Custom Avatar — ${displayName}`,
            body: `Current custom avatar:\n${customAvatars[targetId]}\n\nCopy a new image URL to your clipboard to replace it, or click Delete to remove.`,
            confirmText: "Delete Custom Avatar",
            onConfirm() {
                delete customAvatars[targetId];
                void dataStore.set(CUSTOM_KEY, customAvatars);
                native.showToast?.(`UserPFP: removed custom avatar for ${displayName}.`, "info");
            },
        });
        return;
    }

    native.showToast?.(`Copy an image URL first, or use /userpfp ${targetId} <url>.`, "info");
}

async function initData(): Promise<void> {
    const savedCustom = await dataStore.get<Record<string, string>>(CUSTOM_KEY);
    if (!running) return;
    if (savedCustom && typeof savedCustom === "object") {
        customAvatars = { ...savedCustom, ...customAvatars };
    }
    const savedRemote = await dataStore.get<Record<string, string>>(CACHE_KEY);
    if (!running) return;
    if (savedRemote && typeof savedRemote === "object") remoteAvatars = { ...savedRemote };

    const url = settings.store.databaseSource?.trim() || DEFAULT_DB_URL;
    try {
        const res = await fetch(url);
        if (!running) return;
        if (res.ok) {
            const parsed = await res.json<{ avatars?: Record<string, string>; }>();
            if (!running) return;
            if (parsed?.avatars && typeof parsed.avatars === "object") {
                remoteAvatars = parsed.avatars;
                await dataStore.set(CACHE_KEY, remoteAvatars);
            }
        }
    } catch {
        // Offline / unreachable: keep cached avatars.
    }
}

definePlugin({
    name: "UserPFP",
    description: "Allows you to set local static or animated avatars for yourself and other users",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [
        { name: "Nexpid", id: "853550207039832084" },
        { name: "thororen", id: "848339671629299742" },
        { name: "soap phia", id: "1012095822957133976" },
        { name: "sketchmyname", id: "1412164910443663491" },
    ],
    settings,

    start() {
        running = true;
        removeUserContext = ui.contextMenus.add("user-context", {
            id: "set-avatar",
            label: "Set Avatar",
            icon: "icons/Pencil.svg",
            onClick(event) {
                const targetId = event.userId || stores.me()?.id || "";
                if (!targetId) {
                    native.showToast?.("UserPFP: no user selected.", "warning");
                    return;
                }
                openSetAvatarFlow(targetId);
            },
        });
        removeProfileSection = ui.profileSections.add("userpfp-avatar", {
            icon: "icons/UserCircle.svg",
            label: "UserPFP Avatar",
            tooltip: "View or set local UserPFP avatar",
            overrideServerAvatars: settings.store.overrideServerAvatars,
            preferNitro: settings.store.preferNitro,
            onClick(event) {
                const targetId = event.userId || stores.me()?.id || "";
                if (!targetId) {
                    native.showToast?.("UserPFP: no user selected.", "warning");
                    return;
                }
                const user = stores.user(targetId);
                const displayName = user?.global_name || user?.username || targetId;
                const url = resolveAvatar(targetId);
                if (url) {
                    const source = customAvatars[targetId] && url === formatAvatarUrl(customAvatars[targetId], true) ? "Custom (local)"
                        : remoteAvatars[targetId] && url === formatAvatarUrl(remoteAvatars[targetId], true) ? "UserPFP Database"
                        : "Discord";
                    ui.modals.confirm({
                        title: `UserPFP — ${displayName}`,
                        body: `Source: ${source}\nURL: ${url}`,
                        confirmText: "Copy & Open Avatar",
                        onConfirm() {
                            native.copyToClipboard?.(url);
                            if (/^https?:\/\//i.test(url)) native.openExternal?.(url);
                            native.showToast?.(`UserPFP: copied avatar URL for ${displayName}.`, "success");
                        },
                    });
                    return;
                }
                openSetAvatarFlow(targetId);
            },
        });
        void initData().then(() => {
            if (!running) return;
            ui.profileSections.update("userpfp-avatar", {
                tooltip: `Lookup available · ${Object.keys(remoteAvatars).length} database avatars`,
            });
        });
    },

    stop() {
        running = false;
        removeUserContext?.();
        removeUserContext = null;
        removeProfileSection?.();
        removeProfileSection = null;
    },

    commands: [
        {
            name: "userpfp",
            description: "Get or set a local UserPFP avatar URL for a user",
            usage: "/userpfp [userId] [url|clear]",
            execute(ctx) {
                const targetId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const action = ctx.args[1];
                if (!targetId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /userpfp <userId> [url|clear]");
                    return { cancel: true };
                }
                if (action === "clear") {
                    delete customAvatars[targetId];
                    void dataStore.set(CUSTOM_KEY, customAvatars);
                    messages.sendBotMessage(ctx.channelId, `Cleared custom avatar for ${targetId}.`);
                } else if (action) {
                    customAvatars[targetId] = action;
                    void dataStore.set(CUSTOM_KEY, customAvatars);
                    messages.sendBotMessage(ctx.channelId, `Set custom avatar for ${targetId}: ${action}`);
                } else {
                    const url = resolveAvatar(targetId);
                    messages.sendBotMessage(
                        ctx.channelId,
                        url ? `UserPFP avatar for ${targetId}: ${url}` : `No UserPFP avatar set for ${targetId}.`,
                    );
                }
                return { cancel: true };
            },
        },
    ],
});
