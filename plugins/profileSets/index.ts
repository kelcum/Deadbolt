import * as DataStore from "@api/DataStore";
import { addProfileSection, updateProfileSection } from "@api/ProfileSections";
import { definePluginSettings } from "@api/Settings";
import { pickJson, saveJson } from "@api/Files";
import { ChannelStore, SelectedChannelStore, UserProfileStore, UserStore } from "@api/Stores";
import { registerStyle } from "@api/Styles";
import { EquicordDevs } from "@utils/constants";
import { copyToClipboard } from "@utils/clipboard";
import { showToast } from "@utils/native";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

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
let running = false;
let removeProfileSection: (() => void) | undefined;
let removeStyle: (() => void) | undefined;

const settings = definePluginSettings({
    avatarSize: {
        type: OptionType.SLIDER,
        description: "Avatar size in preset list.",
        markers: [56, 64, 72, 80, 88, 96],
        stickToMarkers: true,
        default: 56,
    },
});

function getUserId(): string {
    return String(UserStore.getCurrentUser()?.id ?? "");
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
    for (const field of [raw.bio, raw.pronouns, raw.globalName, raw.global_name]) {
        if (field != null && typeof field !== "string") return null;
    }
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

async function loadSectionPresets(section: PresetSection, userId: string): Promise<ProfilePreset[]> {
    const key = getPresetsKey(section, userId);
    const stored = await DataStore.get<any[]>(key);
    if (Array.isArray(stored)) {
        return stored.map(normalizePreset).filter((p): p is ProfilePreset => p !== null);
    }

    if (section === "main") {
        const legacyCandidates = [
            await DataStore.get<any[]>(LEGACY_LOCAL_KEY),
            await DataStore.get<any[]>(`${LEGACY_PRESETS_KEY}:${userId}:main`),
            await DataStore.get<any[]>(LEGACY_PRESETS_KEY),
        ];
        const found = legacyCandidates.find(c => Array.isArray(c) && c.length > 0);
        if (found) {
            const migrated = found.map(normalizePreset).filter((p): p is ProfilePreset => p !== null);
            await DataStore.set(key, migrated);
            return migrated;
        }
    }
    return [];
}

let generation = 0;
let owner = "";
let panel: Equicord.CustomModalHandle | undefined;
let writing = false;

async function reload() {
    const token = ++generation;
    owner = "";
    panel?.close();
    panel = undefined;
    mainPresets = [];
    serverPresets = [];
    activeSection = "main";
    const id = getUserId();
    syncProfileSection();
    if (!id) return;
    const [main, server] = await Promise.all([loadSectionPresets("main", id), loadSectionPresets("server", id)]);
    if (token !== generation || id !== getUserId()) return;
    owner = id;
    mainPresets = main;
    serverPresets = server;
    syncProfileSection();
}

function openPresets() {
    const id = owner;
    if (!id || id !== getUserId() || writing) {
        showToast?.("Profile sets are not ready yet.", "warning");
        return;
    }
    panel?.close();
    let index = 0;
    let name = getPresets()[0]?.name ?? "";
    let confirming = false;
    let busy = false;
    const current = () => panel === modal && id === owner && id === getUserId();
    function select(i: number) {
        index = Math.max(0, Math.min(i, getPresets().length - 1));
        name = getPresets()[index]?.name ?? "";
        confirming = false;
    }
    function body(): Equicord.UiNode {
        const list = getPresets();
        const preset = list[index];
        const button = (action: string, label: string, disabled = false): Equicord.UiNode => ({
            type: "button", id: "preset-" + action, action, label, disabled: disabled || busy,
            variant: action === "delete" ? "critical-secondary" : "secondary",
        });
        const row = (...children: Equicord.UiNode[]): Equicord.UiNode => ({ type: "row", gap: 6, children });
        const children: Equicord.UiNode[] = [
            { type: "tabs", items: [{ id: "main", label: "Main" }, { id: "server", label: "Server" }], active: activeSection, action: "section" },
            { type: "text", text: "Save cached profile details locally. Copy individual fields to your profile editor.", color: "muted" },
        ];
        if (preset) {
            children.push(
                { type: "select", id: "presets-" + activeSection, action: "select", value: String(index),
                    options: list.map((p, i) => ({ value: String(i), label: p.name })) },
                { type: "text", text: [preset.globalName, preset.pronouns, preset.bio].filter(Boolean).join("\n") || "No text fields" },
                row(button("bio", "Copy bio", !preset.bio), button("pronouns", "Copy pronouns", !preset.pronouns), button("globalName", "Copy name", !preset.globalName)),
                row(button("up", "Move up", !index), button("down", "Move down", index === list.length - 1), button("rename", "Rename"), button("delete", confirming ? "Confirm delete" : "Delete")),
            );
        }
        children.push(
            { type: "input", id: "preset-name-" + activeSection + index, value: name, placeholder: "Preset name", action: "name" },
            row(button("save", "Save new"), button("update", "Update", !preset), button("import", "Import"), button("export", "Export", !list.length)),
        );
        if (confirming) children.push(button("cancel", "Cancel deletion"));
        return { type: "stack", gap: 10, children };
    }
    const modal: Equicord.CustomModalHandle = openModal({
        title: "Profile Sets", body: body(),
        async onAction(action, value) {
            if (!current() || busy) return;
            if (action === "name" && typeof value === "string") {
                name = value;
                return;
            }
            const section = activeSection;
            const next = getPresets().slice();
            const preset = next[index];
            const remove = action === "delete" && confirming;
            confirming = false;
            busy = true;
            let target = index;
            try {
                const tab = action.startsWith("section:") ? action.slice(8) : action === "section" ? value : undefined;
                if (tab === "main" || tab === "server") {
                    activeSection = tab;
                    return select(0);
                }
                if (action === "select") return select(Number(value));
                if (action === "export") {
                    await saveJson("ProfileSets-" + section + ".json", JSON.stringify(next, null, 2));
                    return;
                }
                if (action === "import") {
                    const content = await pickJson();
                    if (!content || !current()) return;
                    const raw = JSON.parse(content);
                    const items = (Array.isArray(raw) ? raw : [raw]).map(normalizePreset);
                    if (!items.length || items.some(p => !p)) {
                        showToast?.("Invalid profile presets.", "warning");
                        return;
                    }
                    target = next.length;
                    next.push(...items as ProfilePreset[]);
                } else if (action === "save" || (preset && action === "update")) {
                    const guild = ChannelStore.getChannel(SelectedChannelStore.getChannelId() ?? "")?.guild_id;
                    const profile = section === "main" ? UserProfileStore.getUserProfile(id) : UserProfileStore.getGuildMemberProfile(id, guild);
                    if (!profile) {
                        showToast?.("Open your profile in the selected context first.", "warning");
                        return;
                    }
                    if (action === "save") target = next.length;
                    next[target] = {
                        ...(action === "update" ? preset : {}),
                        name: action === "update" ? preset.name : name.trim() || "Preset " + (target + 1),
                        timestamp: Date.now(), bio: profile.bio ?? null, pronouns: profile.pronouns ?? null,
                        accentColor: profile.accentColor, themeColors: profile.themeColors ?? null,
                        ...(section === "main" ? { globalName: UserStore.getCurrentUser()?.global_name ?? null } : {}),
                    };
                } else if (!preset) return;
                else if (action === "bio" || action === "globalName" || action === "pronouns") {
                    const ok = preset[action] && copyToClipboard?.(preset[action]);
                    showToast?.(ok ? "Copied" : "Copy failed", ok ? "success" : "critical");
                    return;
                } else if (action === "rename" && name.trim()) next[index] = { ...preset, name: name.trim() };
                else if (action === "up" || action === "down") {
                    target += action === "up" ? -1 : 1;
                    if (!next[target]) return;
                    [next[index], next[target]] = [next[target], preset];
                } else if (remove) next.splice(index, 1);
                else {
                    confirming = action === "delete";
                    return;
                }
                writing = true;
                try {
                    await DataStore.set(getPresetsKey(section, id), next);
                } finally {
                    writing = false;
                }
                if (owner !== id || getUserId() !== id) return;
                setPresets(next, section);
                syncProfileSection();
                select(target);
            } catch {
                if (current()) showToast?.("Could not read or save profile sets.", "critical");
            } finally {
                busy = false;
                if (current()) modal.update({ body: body() });
            }
        },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    panel = modal;
}

function syncProfileSection(): void {
    if (!running) return;
    const total = mainPresets.length + serverPresets.length;
    const meta = {
        label: total ? `Profile Sets (${total})` : "Profile Sets",
        icon: "icons/UserSquare.svg",
        tooltip: `Saved profile presets (Main: ${mainPresets.length}, Server: ${serverPresets.length})`,
        color: "default" as const,
        avatarSize: settings.store.avatarSize,
    };
    if (!removeProfileSection) {
        removeProfileSection = addProfileSection("profile-sets", {
            ...meta,
            onClick: openPresets,
        });
    } else {
        updateProfileSection("profile-sets", meta);
    }
}

definePlugin({
    name: "ProfileSets",
    description: "Allows you to save and load different profile presets.",
    tags: ["Appearance", "Customisation", "Utility"],
    authors: [EquicordDevs.omaw, EquicordDevs.justjxke],
    settings,

    toolboxActions: { "Open Profile Sets": openPresets },
    async start() {
        running = true;
        removeStyle = registerStyle(STYLE_ID, STYLE_CSS);
        await reload();
    },

    stop() {
        running = false;
        generation++;
        panel?.close();
        panel = undefined;
        owner = "";
        mainPresets = [];
        serverPresets = [];
        removeStyle?.();
        removeStyle = undefined;
        removeProfileSection?.();
        removeProfileSection = undefined;
    },

    gateway: {
        READY() {
            if (running) void reload();
        },
    },
});
