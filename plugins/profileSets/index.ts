const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages, RestAPI, files, ui, native, styles, userSettings } = equicord;

const LEGACY_LOCAL_KEY = "ProfileSets_presets";
const LEGACY_PRESETS_KEY = "ProfileDataset";
const MAIN_PRESETS_KEY = "ProfilePresets_v2_Main";
const SERVER_PRESETS_KEY = "ProfilePresets_v2_Server";
const STYLE_ID = "profile-sets";

const STYLE_CSS = `.vc-profile-presets-section {
    margin-bottom: 20px;
    max-width: 660px;
    width: 100%;
}
.vc-profile-presets-list-container {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 12px;
    padding: 12px;
    background-color: var(--background-secondary);
    border-radius: 8px;
    border: 2px solid var(--background-modifier-accent);
}
.vc-profile-presets-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 10px 12px;
    background-color: var(--background-primary);
    border-radius: 6px;
    cursor: pointer;
}
.vc-profile-presets-avatar {
    border-radius: 50%;
    border: 2px solid var(--background-tertiary);
    flex-shrink: 0;
}`;

type PresetSection = "main" | "server";

interface CustomStatusData {
    text?: string;
    emojiId?: string;
    emojiName?: string;
    expiresAtMs?: string;
}

interface ProfilePreset {
    name: string;
    timestamp: number;
    avatarDataUrl?: string | null;
    bannerDataUrl?: string | null;
    bio?: string | null;
    accentColor?: number | null;
    themeColors?: number[] | null;
    globalName?: string | null;
    pronouns?: string | null;
    avatarDecoration?: { asset: string; skuId: string; label?: string; type?: number } | null;
    profileEffect?: { skuId: string; title?: string; [key: string]: unknown } | null;
    nameplate?: { skuId: string; asset?: string; label?: string; palette?: string; type?: number } | null;
    primaryGuildId?: string | null;
    customStatus?: CustomStatusData | null;
    displayNameStyles?: { fontId?: number; effectId?: number; font_id?: number; effect_id?: number; colors?: number[] } | null;
    // Legacy snake_case compatibility
    global_name?: string | null;
    accent_color?: number | null;
    theme_colors?: number[] | null;
    avatar_url?: string | null;
    banner_url?: string | null;
}

let activeSection: PresetSection = "main";
let mainPresets: ProfilePreset[] = [];
let serverPresets: ProfilePreset[] = [];
let currentPresetIndex = -1;
let lastRandomIndex = -1;
let running = false;
let removeProfileSection: (() => void) | undefined;
let removeStyle: (() => void) | undefined;

const settings = definePluginSettings({
    avatarSize: {
        type: OptionType.SLIDER,
        description: "Avatar size in preset list.",
        markers: [56, 64, 72, 80, 88, 96],
        default: 56,
    },
});

function getUserId(): string {
    return String(stores.me()?.id ?? "default");
}

function getPresetsKey(section: PresetSection, userId = getUserId()): string {
    return `${section === "main" ? MAIN_PRESETS_KEY : SERVER_PRESETS_KEY}:${userId}`;
}

function getPresets(section: PresetSection = activeSection): ProfilePreset[] {
    return section === "server" ? serverPresets : mainPresets;
}

function setPresets(next: ProfilePreset[], section: PresetSection = activeSection): void {
    if (section === "server") serverPresets = next;
    else mainPresets = next;
}

function normalizePreset(raw: any): ProfilePreset | null {
    if (!raw || typeof raw !== "object" || typeof raw.name !== "string" || !raw.name.trim()) return null;
    const timestamp = typeof raw.timestamp === "number" && Number.isFinite(raw.timestamp) ? raw.timestamp : Date.now();
    const globalName = raw.globalName !== undefined ? raw.globalName : raw.global_name;
    const accentColor = raw.accentColor !== undefined ? raw.accentColor : raw.accent_color;
    const themeColors = raw.themeColors !== undefined ? raw.themeColors : raw.theme_colors;
    const avatarDataUrl = raw.avatarDataUrl !== undefined ? raw.avatarDataUrl : raw.avatar_url;
    const bannerDataUrl = raw.bannerDataUrl !== undefined ? raw.bannerDataUrl : raw.banner_url;
    return {
        ...raw,
        name: raw.name.trim(),
        timestamp,
        globalName,
        accentColor,
        themeColors,
        avatarDataUrl,
        bannerDataUrl,
    };
}

async function loadSectionPresets(section: PresetSection): Promise<void> {
    const userId = getUserId();
    const key = getPresetsKey(section, userId);
    const stored = await dataStore.get<any[]>(key);
    if (Array.isArray(stored)) {
        setPresets(stored.map(normalizePreset).filter((p): p is ProfilePreset => p !== null), section);
        return;
    }

    if (section === "main") {
        const legacyCandidates = [
            await dataStore.get<any[]>(LEGACY_LOCAL_KEY),
            await dataStore.get<any[]>(`${LEGACY_PRESETS_KEY}:${userId}:main`),
            await dataStore.get<any[]>(LEGACY_PRESETS_KEY),
        ];
        const found = legacyCandidates.find(c => Array.isArray(c) && c.length > 0);
        if (found) {
            const migrated = found.map(normalizePreset).filter((p): p is ProfilePreset => p !== null);
            setPresets(migrated, "main");
            await dataStore.set(key, migrated);
            return;
        }
    }
    setPresets([], section);
}

async function saveSectionPresets(section: PresetSection = activeSection): Promise<void> {
    const key = getPresetsKey(section);
    await dataStore.set(key, getPresets(section));
}

function captureCurrentProfileSync(section: PresetSection, bioOverride?: string): Omit<ProfilePreset, "name" | "timestamp"> {
    const me = stores.me();
    const customStatusRaw = userSettings.get<Record<string, any> | null>("custom_status", null);
    const customStatus: CustomStatusData | null = section === "server"
        ? null
        : customStatusRaw && typeof customStatusRaw === "object"
            ? {
                text: String(customStatusRaw.text ?? ""),
                emojiId: String(customStatusRaw.emoji_id ?? customStatusRaw.emojiId ?? "0"),
                emojiName: String(customStatusRaw.emoji_name ?? customStatusRaw.emojiName ?? ""),
                expiresAtMs: String(customStatusRaw.expires_at ?? customStatusRaw.expiresAtMs ?? "0"),
            }
            : null;

    const userId = typeof me?.id === "string" ? me.id : "";
    const avatarHash = typeof me?.avatar === "string" ? me.avatar : null;
    const bannerHash = typeof me?.banner === "string" ? me.banner : null;
    const avatarDataUrl = avatarHash && userId
        ? `https://cdn.discordapp.com/avatars/${userId}/${avatarHash}.${avatarHash.startsWith("a_") ? "gif" : "png"}?size=512`
        : null;
    const bannerDataUrl = bannerHash && userId
        ? `https://cdn.discordapp.com/banners/${userId}/${bannerHash}.${bannerHash.startsWith("a_") ? "gif" : "png"}?size=1024`
        : null;

    return {
        avatarDataUrl,
        bannerDataUrl,
        bio: bioOverride !== undefined && bioOverride.length > 0 ? bioOverride : (typeof me?.bio === "string" ? me.bio : ""),
        accentColor: typeof me?.accent_color === "number" ? me.accent_color : null,
        themeColors: Array.isArray(me?.theme_colors) ? [...me.theme_colors] : null,
        globalName: typeof me?.global_name === "string" ? me.global_name : null,
        pronouns: typeof me?.pronouns === "string" ? me.pronouns : undefined,
        avatarDecoration: me?.avatar_decoration_data
            ? {
                asset: String(me.avatar_decoration_data.asset ?? ""),
                skuId: String(me.avatar_decoration_data.sku_id ?? ""),
            }
            : null,
        primaryGuildId: section === "server" ? null : (me?.primary_guild?.identity_guild_id ?? null),
        customStatus,
    };
}

function syncProfileSection(): void {
    if (!running) return;
    const total = mainPresets.length + serverPresets.length;
    const meta = {
        label: total ? `Profile Sets (${total})` : "Profile Sets",
        icon: "icons/UserSquare.svg",
        tooltip: `Manage saved profile presets via /profileset (Main: ${mainPresets.length}, Server: ${serverPresets.length})`,
        color: "default" as const,
        avatarSize: settings.store.avatarSize,
    };
    if (!removeProfileSection) {
        removeProfileSection = ui.profileSections.add("profile-sets", {
            ...meta,
            onClick: () => {
                const list = getPresets();
                const lines = list.length
                    ? list.map((p, idx) => `${idx + 1}. ${p.name}${p.bio ? ` — ${p.bio.slice(0, 60)}` : ""}`).join("\n")
                    : `No ${activeSection} presets saved yet. Use /profileset save <name> [bio].`;
                ui.modals.alert(`Profile Sets — ${activeSection === "server" ? "Server" : "Main"} (${list.length})`, lines);
            },
        });
    } else {
        ui.profileSections.update("profile-sets", meta);
    }
}

async function applyPreset(preset: ProfilePreset, guildId?: string): Promise<void> {
    const bio = preset.bio;
    const pronouns = preset.pronouns;
    const globalName = preset.globalName !== undefined ? preset.globalName : preset.global_name;
    const accentColor = preset.accentColor !== undefined ? preset.accentColor : preset.accent_color;
    const themeColors = preset.themeColors !== undefined ? preset.themeColors : preset.theme_colors;
    const avatarDataUrl = preset.avatarDataUrl !== undefined ? preset.avatarDataUrl : preset.avatar_url;
    const bannerDataUrl = preset.bannerDataUrl !== undefined ? preset.bannerDataUrl : preset.banner_url;

    if (guildId) {
        const guildBody: Record<string, any> = {};
        if (bio !== undefined) guildBody.bio = bio ?? "";
        if (pronouns !== undefined) guildBody.pronouns = pronouns ?? "";
        if (globalName !== undefined) guildBody.nick = globalName ?? null;
        if (typeof avatarDataUrl === "string" && avatarDataUrl.startsWith("data:")) guildBody.avatar = avatarDataUrl;
        if (typeof bannerDataUrl === "string" && bannerDataUrl.startsWith("data:")) guildBody.banner = bannerDataUrl;
        if (Object.keys(guildBody).length > 0) {
            await RestAPI.patch({ url: `/guilds/${guildId}/members/@me`, body: guildBody });
        }
        return;
    }

    const profileBody: Record<string, any> = {};
    if (bio !== undefined) profileBody.bio = bio ?? "";
    if (pronouns !== undefined) profileBody.pronouns = pronouns ?? "";
    if (accentColor !== undefined) profileBody.accent_color = accentColor;
    if (themeColors !== undefined) profileBody.theme_colors = themeColors;
    if (preset.profileEffect?.skuId) profileBody.profile_effect_id = preset.profileEffect.skuId;
    if (Object.keys(profileBody).length > 0) {
        await RestAPI.patch({ url: "/users/@me/profile", body: profileBody });
    }

    const me = stores.me();
    const userBody: Record<string, any> = {};
    if (globalName !== undefined && globalName !== (me?.global_name ?? null)) {
        userBody.global_name = globalName;
    }
    if (typeof avatarDataUrl === "string" && avatarDataUrl.startsWith("data:")) {
        userBody.avatar = avatarDataUrl;
    }
    if (typeof bannerDataUrl === "string" && bannerDataUrl.startsWith("data:")) {
        userBody.banner = bannerDataUrl;
    }
    if (Object.keys(userBody).length > 0) {
        await RestAPI.patch({ url: "/users/@me", body: userBody });
    }

    if (preset.primaryGuildId !== undefined && preset.primaryGuildId !== (me?.primary_guild?.identity_guild_id ?? null)) {
        await RestAPI.put({
            url: "/users/@me/clan",
            body: {
                identity_guild_id: preset.primaryGuildId ?? null,
                identity_enabled: Boolean(preset.primaryGuildId),
            },
        }).catch(() => {});
    }

    if (preset.customStatus && typeof preset.customStatus === "object") {
        const expiresNum = Number(preset.customStatus.expiresAtMs ?? 0);
        await userSettings.update({
            custom_status: {
                text: preset.customStatus.text ?? "",
                emoji_id: preset.customStatus.emojiId && preset.customStatus.emojiId !== "0" ? preset.customStatus.emojiId : null,
                emoji_name: preset.customStatus.emojiName || null,
                expires_at: expiresNum > Date.now() ? new Date(expiresNum).toISOString() : null,
            },
        }).catch(() => {});
    }
}

function findPresetIndex(name: string, section: PresetSection = activeSection): number {
    const lower = name.toLowerCase();
    return getPresets(section).findIndex(p => p.name.toLowerCase() === lower);
}

definePlugin({
    name: "ProfileSets",
    description: "Allows you to save and load different profile presets.",
    tags: ["Appearance", "Customisation", "Utility"],
    authors: [
        { name: "omaw", id: "1155026301791514655" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    settings,

    async start() {
        running = true;
        removeStyle = styles.register(STYLE_ID, STYLE_CSS);
        await Promise.all([loadSectionPresets("main"), loadSectionPresets("server")]);
        if (!running) return;
        syncProfileSection();
    },

    stop() {
        running = false;
        removeStyle?.();
        removeStyle = undefined;
        removeProfileSection?.();
        removeProfileSection = undefined;
        currentPresetIndex = -1;
        lastRandomIndex = -1;
    },

    gateway: {
        READY() {
            void Promise.all([loadSectionPresets("main"), loadSectionPresets("server")]).then(() => {
                if (running) syncProfileSection();
            });
        },
    },

    commands: [
        {
            name: "profileset",
            description: "Save, apply, randomize, update, reorder, search, rename, delete, export, or import Discord profile presets",
            usage: "/profileset <save|update|apply|random|list|search|move|rename|delete|section|export|import> [args]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const name = (ctx.args[1] || "").trim();
                const rest = ctx.args.slice(2).join(" ").trim();
                const list = getPresets();

                if (sub === "section") {
                    const target = name.toLowerCase();
                    if (target === "main" || target === "server") {
                        activeSection = target;
                        currentPresetIndex = -1;
                        lastRandomIndex = -1;
                        syncProfileSection();
                        messages.sendBotMessage(ctx.channelId, `Switched ProfileSets section to "${activeSection}" (${getPresets().length} presets).`);
                    } else {
                        messages.sendBotMessage(ctx.channelId, `Active section: ${activeSection} (main: ${mainPresets.length}, server: ${serverPresets.length}). Use /profileset section main|server.`);
                    }
                } else if (sub === "save" && name) {
                    const snapshot = captureCurrentProfileSync(activeSection, rest || undefined);
                    const entry: ProfilePreset = {
                        name,
                        timestamp: Date.now(),
                        ...snapshot,
                    };
                    const next = [...list.filter(p => p.name.toLowerCase() !== name.toLowerCase()), entry];
                    setPresets(next);
                    void saveSectionPresets();
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Saved ${activeSection} profile preset "${name}" (${next.length} total).`);
                } else if (sub === "update" && name) {
                    const idx = findPresetIndex(name);
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    const snapshot = captureCurrentProfileSync(activeSection, rest || undefined);
                    list[idx] = { ...list[idx], ...snapshot, timestamp: Date.now() };
                    void saveSectionPresets();
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Updated profile preset "${list[idx].name}".`);
                } else if (sub === "apply" && name) {
                    const idx = findPresetIndex(name);
                    const preset = idx >= 0 ? list[idx] : undefined;
                    if (!preset) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    currentPresetIndex = idx;
                    const targetGuildId = rest && /^\d{17,20}$/.test(rest) ? rest : undefined;
                    void applyPreset(preset, targetGuildId)
                        .then(() => messages.sendBotMessage(ctx.channelId, `Applied profile preset "${preset.name}".`))
                        .catch(() => messages.sendBotMessage(ctx.channelId, `Failed to apply profile preset "${preset.name}".`));
                } else if (sub === "random") {
                    if (!list.length) {
                        messages.sendBotMessage(ctx.channelId, `No ${activeSection} profile presets saved.`);
                        return { cancel: true };
                    }
                    let nextIndex = Math.floor(Math.random() * list.length);
                    if (list.length > 1 && nextIndex === lastRandomIndex) {
                        let attempts = 0;
                        while (attempts < 5 && nextIndex === lastRandomIndex) {
                            nextIndex = Math.floor(Math.random() * list.length);
                            attempts++;
                        }
                    }
                    lastRandomIndex = nextIndex;
                    currentPresetIndex = nextIndex;
                    const preset = list[nextIndex];
                    const targetGuildId = name && /^\d{17,20}$/.test(name) ? name : undefined;
                    void applyPreset(preset, targetGuildId)
                        .then(() => messages.sendBotMessage(ctx.channelId, `Applied random profile preset "${preset.name}".`))
                        .catch(() => messages.sendBotMessage(ctx.channelId, `Failed to apply profile preset "${preset.name}".`));
                } else if (sub === "rename" && name && rest) {
                    const idx = findPresetIndex(name);
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    list[idx] = { ...list[idx], name: rest, timestamp: Date.now() };
                    void saveSectionPresets();
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Renamed profile preset "${name}" to "${rest}".`);
                } else if (sub === "move" && name && rest) {
                    const idx = findPresetIndex(name);
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    let toIndex = idx;
                    const dir = rest.toLowerCase();
                    if (dir === "up") toIndex = Math.max(0, idx - 1);
                    else if (dir === "down") toIndex = Math.min(list.length - 1, idx + 1);
                    else if (dir === "top" || dir === "first") toIndex = 0;
                    else {
                        const parsed = Number.parseInt(dir, 10);
                        if (!Number.isNaN(parsed)) toIndex = Math.max(0, Math.min(list.length - 1, parsed - 1));
                    }
                    const [item] = list.splice(idx, 1);
                    list.splice(toIndex, 0, item);
                    void saveSectionPresets();
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Moved profile preset "${item.name}" to position ${toIndex + 1}.`);
                } else if (sub === "delete" && name) {
                    const idx = findPresetIndex(name);
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Profile preset "${name}" not found.`);
                        return { cancel: true };
                    }
                    list.splice(idx, 1);
                    if (currentPresetIndex === idx) currentPresetIndex = -1;
                    else if (currentPresetIndex > idx) currentPresetIndex--;
                    void saveSectionPresets();
                    syncProfileSection();
                    messages.sendBotMessage(ctx.channelId, `Deleted profile preset "${name}".`);
                } else if (sub === "search" && name) {
                    const query = [name, rest].filter(Boolean).join(" ").toLowerCase();
                    const matches = list.filter(p => p.name.toLowerCase().includes(query));
                    messages.sendBotMessage(
                        ctx.channelId,
                        matches.length
                            ? `Matching ${activeSection} presets (${matches.length}):\n${matches.map(p => `• ${p.name}${p.bio ? ` — ${p.bio.slice(0, 50)}` : ""}`).join("\n")}`
                            : `No ${activeSection} presets match "${query}".`,
                    );
                } else if (sub === "export") {
                    const filename = `profile-presets-${activeSection}-${Date.now()}.json`;
                    void files.saveJson(filename, JSON.stringify(list, null, 2))
                        .then(ok => native.showToast?.(ok ? `Exported ${list.length} profile presets.` : "Export cancelled.", ok ? "success" : "info"))
                        .catch(() => native.showToast?.("Failed to export profile presets.", "danger"));
                } else if (sub === "import") {
                    const mode = name.toLowerCase();
                    void files.pickJson()
                        .then(raw => {
                            if (!raw) return;
                            const parsed = JSON.parse(raw);
                            if (!Array.isArray(parsed)) {
                                native.showToast?.("Failed to import presets. The file might be invalid.", "danger");
                                return;
                            }
                            const valid = parsed.map(normalizePreset).filter((p): p is ProfilePreset => p !== null);
                            if (!valid.length) {
                                native.showToast?.("Failed to import presets. The file might be invalid.", "danger");
                                return;
                            }
                            const commit = (override: boolean) => {
                                setPresets(override ? valid : [...getPresets(), ...valid]);
                                void saveSectionPresets();
                                syncProfileSection();
                                native.showToast?.(`Imported ${valid.length} profile presets.`, "success");
                            };
                            if (mode === "override") {
                                commit(true);
                            } else if (mode === "merge" || list.length === 0) {
                                commit(false);
                            } else {
                                ui.modals.confirm({
                                    title: "Import Profiles",
                                    body: `You have ${list.length} existing profiles in this section. Confirm to override them (or use /profileset import merge).`,
                                    confirmText: "Override",
                                    onConfirm: () => commit(true),
                                });
                            }
                        })
                        .catch(() => native.showToast?.("Failed to import presets. The file might be invalid.", "danger"));
                } else {
                    const lines = list.map((p, i) => `${i + 1}. ${p.name}${i === currentPresetIndex ? " [active]" : ""}${p.bio ? ` — ${p.bio.slice(0, 50)}` : ""}`);
                    messages.sendBotMessage(
                        ctx.channelId,
                        lines.length
                            ? `Profile presets (${activeSection}):\n${lines.join("\n")}`
                            : `No ${activeSection} profile presets saved.`,
                    );
                }
                return { cancel: true };
            },
        },
    ],
});
