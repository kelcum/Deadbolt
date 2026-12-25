import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

type ThemeColors = [primary: number, accent: number];

const DECODE_RE = /\[#([a-fA-F0-9]{1,6}),#([a-fA-F0-9]{1,6})\]/;
const profileCache = new Map<string, { bio: string; themeColors: ThemeColors | null; nitroColors: number[] | null; }>();

function encode([primary, accent]: ThemeColors): string {
    const message = `[#${primary.toString(16).padStart(6, "0")},#${accent.toString(16).padStart(6, "0")}]`;
    const encoded = Array.from(message)
        .map(x => x.codePointAt(0)!)
        .filter(x => x >= 0x20 && x <= 0x7f)
        .map(x => String.fromCodePoint(x + 0xe0000))
        .join("");
    return " " + encoded;
}

function decode(bio: string | null | undefined): ThemeColors | null {
    if (!bio) return null;
    let ascii = "";
    for (const ch of bio) {
        const cp = ch.codePointAt(0)!;
        if (cp >= 0xe0000 && cp <= 0xe007f) {
            ascii += String.fromCodePoint(cp - 0xe0000);
        }
    }
    const match = ascii.match(DECODE_RE);
    if (!match) return null;
    return [parseInt(match[1], 16), parseInt(match[2], 16)];
}

function toHex(color: number): string {
    return `#${(color & 0xffffff).toString(16).padStart(6, "0")}`;
}

function parseHex(value: string): number | null {
    const hex = value.trim().replace(/^#/, "");
    if (!/^[0-9a-f]{6}$/i.test(hex)) return null;
    return parseInt(hex, 16);
}

function extractBioAndNitro(profile: Record<string, any> | undefined): { bio: string; nitroColors: number[] | null; } {
    const guildBio = typeof profile?.guild_member_profile?.bio === "string" ? profile.guild_member_profile.bio : "";
    const userBio = typeof profile?.user_profile?.bio === "string" ? profile.user_profile.bio : "";
    const bio = decode(guildBio) ? guildBio : userBio || guildBio;
    const guildColors = Array.isArray(profile?.guild_member_profile?.theme_colors) ? profile.guild_member_profile.theme_colors : null;
    const userColors = Array.isArray(profile?.user_profile?.theme_colors) ? profile.user_profile.theme_colors : null;
    const nitroColors = guildColors?.length ? guildColors : userColors?.length ? userColors : null;
    return { bio, nitroColors };
}

function resolveCachedProfile(userId: string, guildId?: string): { bio: string; themeColors: ThemeColors | null; nitroColors: number[] | null; } | undefined {
    const nativeProfile = equicord.stores.profile(userId, guildId);
    if (nativeProfile) {
        const { bio, nitroColors } = extractBioAndNitro(nativeProfile);
        const cached = profileCache.get(userId);
        if (cached && cached.bio === bio) {
            cached.nitroColors = nitroColors;
            return cached;
        }
        const entry = { bio, themeColors: decode(bio), nitroColors };
        profileCache.set(userId, entry);
        return entry;
    }
    return profileCache.get(userId);
}

function applyDecodedToUser(user: Record<string, any> | undefined): boolean {
    if (!user || typeof user !== "object" || typeof user.bio !== "string") return false;
    if (settings.store.nitroFirst && Array.isArray(user.theme_colors) && user.theme_colors.length >= 2) return false;
    const decoded = decode(user.bio);
    if (!decoded) return false;
    user.theme_colors = decoded;
    return true;
}

const settings = definePluginSettings({
    nitroFirst: {
        description: "Default color source if both are present",
        type: OptionType.SELECT,
        options: [
            { label: "Nitro colors", value: true, default: true },
            { label: "Fake colors", value: false },
        ],
    },
});

let primaryColor = 0x5865f2;
let accentColor = 0xeb459e;
let loadedSelf = false;
const renderedCopyMap = new Map<string, ThemeColors>();

function loadSelfColorsFromCache(): void {
    if (loadedSelf) return;
    const me = UserStore.getCurrentUser();
    if (!me?.id) return;
    const cached = resolveCachedProfile(me.id);
    if (cached?.themeColors) {
        [primaryColor, accentColor] = cached.themeColors;
        loadedSelf = true;
    }
}

definePlugin({
    name: "FakeProfileThemes",
    description: "Allows profile theming by hiding the colors in your bio thanks to invisible 3y3 encoding",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.Alyxia, Devs.Remty],
    isVencord: true,
    settings,

    settingsAboutComponent() {
        loadSelfColorsFromCache();
        return {
            type: "stack",
            gap: 8,
            children: [
                { type: "heading", title: "Usage" },
                {
                    type: "text",
                    text: "Pick Primary and Accent colors below, click Copy 3y3, and paste the invisible text anywhere in your Discord bio.",
                    color: "muted",
                },
                { type: "divider" },
                { type: "heading", title: "Color Pickers" },
                {
                    type: "row",
                    gap: 12,
                    align: "center",
                    children: [
                        { type: "color", id: "fpt-primary", value: toHex(primaryColor), placeholder: "#5865f2", action: "primary" },
                        { type: "color", id: "fpt-accent", value: toHex(accentColor), placeholder: "#eb459e", action: "accent" },
                    ],
                },
                {
                    type: "row",
                    gap: 8,
                    align: "center",
                    children: [
                        { type: "badge", text: `Primary ${toHex(primaryColor)}`, bg: toHex(primaryColor), color: "#ffffff" },
                        { type: "badge", text: `Accent ${toHex(accentColor)}`, bg: toHex(accentColor), color: "#ffffff" },
                    ],
                },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "button", id: "fpt-copy", label: "Copy 3y3", icon: "icons/Copy.svg", variant: "primary", action: "copy" },
                        { type: "button", id: "fpt-load", label: "Load From My Bio", icon: "icons/Refresh.svg", variant: "secondary", action: "load" },
                    ],
                },
            ],
        };
    },

    onAboutAction(action, value) {
        if (action === "primary" && typeof value === "string") {
            const parsed = parseHex(value);
            if (parsed !== null) {
                primaryColor = parsed;
                loadedSelf = true;
                equicord.refreshSettingsTab();
            }
        } else if (action === "accent" && typeof value === "string") {
            const parsed = parseHex(value);
            if (parsed !== null) {
                accentColor = parsed;
                loadedSelf = true;
                equicord.refreshSettingsTab();
            }
        } else if (action === "copy") {
            if (copyToClipboard?.(encode([primaryColor, accentColor]))) {
                showToast?.("Copied 3y3 to clipboard!", "success");
            }
        } else if (action === "load") {
            const me = UserStore.getCurrentUser();
            if (!me?.id) return;
            void RestAPI.get<Record<string, any>>({ url: `/users/${me.id}/profile` }).then(res => {
                const { bio, nitroColors } = extractBioAndNitro(res.body);
                const decoded = decode(bio);
                profileCache.set(me.id, { bio, themeColors: decoded, nitroColors });
                if (!decoded) {
                    showToast?.("No 3y3 theme colors found in your bio.", "info");
                    return;
                }
                [primaryColor, accentColor] = decoded;
                loadedSelf = true;
                equicord.refreshSettingsTab();
                showToast?.("Loaded 3y3 colors from your bio.", "success");
            }).catch(() => showToast?.("Could not load your profile.", "critical"));
        }
    },

    renderProfileSection: {
        async render({ userId }) {
            const channelId = SelectedChannelStore.getChannelId();
            const guildId = channelId ? ChannelStore.getChannel(channelId)?.guild_id : undefined;
            let entry = resolveCachedProfile(userId, guildId);
            if (!entry) {
                try {
                    const res = await RestAPI.get<Record<string, any>>({
                        url: `/users/${userId}/profile`,
                        query: guildId ? { guild_id: guildId } : undefined,
                    });
                    const { bio, nitroColors } = extractBioAndNitro(res.body);
                    entry = { bio, themeColors: decode(bio), nitroColors };
                    profileCache.set(userId, entry);
                } catch {
                    return null;
                }
            }
            if (!entry.themeColors) return null;
            if (settings.store.nitroFirst && entry.nitroColors?.length) return null;
            const [primary, accent] = entry.themeColors;
            renderedCopyMap.set(userId, entry.themeColors);
            return {
                type: "card",
                gap: 6,
                padding: 8,
                bordered: true,
                children: [
                    { type: "text", text: "Fake Profile Theme (3y3)", size: 12, weight: 600 },
                    {
                        type: "row",
                        gap: 6,
                        wrap: true,
                        align: "center",
                        children: [
                            { type: "dot", color: toHex(primary), size: 12 },
                            { type: "text", text: toHex(primary), size: 12 },
                            { type: "dot", color: toHex(accent), size: 12 },
                            { type: "text", text: toHex(accent), size: 12 },
                            { type: "button", id: `fpt-copy-${userId}`, label: "Copy 3y3", variant: "secondary", size: "small", action: `copy:${userId}` },
                        ],
                    },
                ],
            };
        },
    },

    gateway: {
        "equicord:extension-click"({ owner, slot, action }: Equicord.UiClickEvent) {
            if (owner !== "FakeProfileThemes" || slot !== "profile_section" || !action?.startsWith("copy:")) return;
            const userId = action.slice(5);
            const colors = renderedCopyMap.get(userId);
            if (colors && copyToClipboard?.(encode(colors))) {
                showToast?.("Copied 3y3 to clipboard!", "success");
            }
        },
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            let changed = applyDecodedToUser(data?.user);
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (applyDecodedToUser(u)) changed = true;
                }
            }
            if (changed) return data;
        },
        USER_UPDATE(data: Record<string, any>) {
            if (applyDecodedToUser(data)) return data;
        },
    },

    stop() {
        profileCache.clear();
        renderedCopyMap.clear();
        loadedSelf = false;
    },
});
