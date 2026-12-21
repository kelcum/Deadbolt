import { definePluginSettings } from "@api/Settings";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const Spacing = {
    COMPACT: 0,
    COZY: 1,
    ROOMY: 2,
} as const;

const githubOrgsCache = new Map<string, string[]>();

function getPlatformUrl(account: Record<string, any>): string | null {
    const type = String(account?.type ?? "").toLowerCase();
    const id = encodeURIComponent(String(account?.id ?? ""));
    const name = encodeURIComponent(String(account?.name ?? ""));
    switch (type) {
        case "github": return name ? `https://github.com/${name}` : null;
        case "twitter":
        case "x": return name ? `https://x.com/${name}` : null;
        case "twitch": return name ? `https://www.twitch.tv/${name}` : null;
        case "youtube": return id ? `https://www.youtube.com/channel/${id}` : null;
        case "steam": return id ? `https://steamcommunity.com/profiles/${id}` : null;
        case "reddit": return name ? `https://www.reddit.com/u/${name}` : null;
        case "spotify": return id ? `https://open.spotify.com/user/${id}` : null;
        case "tiktok": return name ? `https://www.tiktok.com/@${name}` : null;
        case "bluesky": return name ? `https://bsky.app/profile/${name}` : null;
        case "instagram": return name ? `https://www.instagram.com/${name}` : null;
        case "facebook": return id ? `https://www.facebook.com/${id}` : null;
        case "ebay": return name ? `https://www.ebay.com/usr/${name}` : null;
        case "soundcloud": return name ? `https://soundcloud.com/${name}` : null;
        case "roblox": return id ? `https://www.roblox.com/users/${id}/profile` : null;
        case "xbox": return name ? `https://www.xbox.com/en-US/play/user/${name}` : null;
        case "domain": return /^[\w.-]+$/.test(account.name) ? `https://${account.name}` : null;
        default: return null;
    }
}

async function fetchGithubOrgs(username: string): Promise<string[]> {
    const key = username.toLowerCase();
    const cached = githubOrgsCache.get(key);
    if (cached) return cached;
    githubOrgsCache.set(key, []);
    try {
        const response = await fetch(`https://api.github.com/users/${encodeURIComponent(username)}/orgs`);
        if (!response.ok) return [];
        const orgs = await response.json<{ login?: string; }[]>();
        const list = Array.isArray(orgs) ? orgs.map(org => String(org?.login ?? "")).filter(Boolean) : [];
        githubOrgsCache.set(key, list);
        return list;
    } catch {
        return [];
    }
}

const settings = definePluginSettings({
    iconSize: {
        type: OptionType.NUMBER,
        description: "Icon size (px)",
        default: 32,
        min: 1,
    },
    iconSpacing: {
        type: OptionType.SELECT,
        description: "Icon margin",
        default: Spacing.COZY,
        options: [
            { label: "Compact", value: Spacing.COMPACT },
            { label: "Cozy", value: Spacing.COZY },
            { label: "Roomy", value: Spacing.ROOMY },
        ],
    },
    showGithubOrgs: {
        type: OptionType.BOOLEAN,
        description: "Show GitHub organizations the user is a member of",
        default: true,
    },
    showOnModal: {
        type: OptionType.BOOLEAN,
        description: "Show connected accounts in the full-size profile modal",
        default: true,
    },
});

definePlugin({
    name: "ShowConnections",
    description: "Show connected accounts in user popouts and the DM sidebar",
    tags: ["Friends", "Appearance"],
    authors: [Devs.TheKodeToad],
    isVencord: true,
    settings,

    renderProfileSection: {
        async render({ userId }) {
            const accounts = equicord.stores.profile(userId)?.connected_accounts;
            if (!Array.isArray(accounts) || !accounts.length) return null;
            const children: Equicord.UiNode[] = [];
            for (const account of accounts) {
                if (!account?.name || !account.type) continue;
                const url = getPlatformUrl(account);
                const image = ["spotify", "youtube", "soundcloud"].includes(account.type)
                    ? `equicord/songlink/${account.type}.png` : undefined;
                const github = account.type === "github";
                children.push({
                    type: "button", id: "connection-" + children.length,
                    label: github ? "" : account.type,
                    tooltip: account.name + (account.verified ? " ✓" : ""),
                    image, icon: github ? "equicord/settings/github.svg" : undefined,
                    action: url ?? "copy:" + account.name,
                    variant: "secondary",
                });
                if (github && settings.store.showGithubOrgs) {
                    for (const org of await fetchGithubOrgs(account.name)) {
                        children.push({
                            type: "button", id: "connection-" + children.length, label: "",
                            icon: "equicord/settings/github.svg", tooltip: org,
                            action: "https://github.com/" + encodeURIComponent(org),
                        });
                    }
                }
            }
            if (!children.length) return null;
            return { type: "row", wrap: true, gap: 4 + settings.store.iconSpacing * 2, children };
        },
    },

    gateway: {
        "equicord:extension-click"({ slot, owner, action }: Equicord.UiClickEvent) {
            if (slot !== "profile_section" || owner !== "ShowConnections" || !action) return;
            if (action.startsWith("https://")) openExternal?.(action);
            else if (action.startsWith("copy:") && copyToClipboard) {
                copyToClipboard(action.slice(5));
                showToast?.("Copied to clipboard!", "success");
            }
        },
    },

    stop() {
        githubOrgsCache.clear();
    },
});
