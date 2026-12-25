import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getLanguageColor } from "./colors";
import { fetchOrgRepos, fetchReposByUserId, fetchReposByUsername, fetchUserInfo, fetchUserOrgs } from "./githubApi";
import { GitHubConnection, RepoGroup, RepoSortMode } from "./types";
import { buildRepoGroups, getLanguageIconUrl, languageSlug, PERSONAL_GROUP_KEY, sortGroups } from "./utils";

interface LoadedProfile {
    username: string;
    totalRepos: number;
    groups: RepoGroup[];
    fetchedAt: number;
    failed?: boolean;
}

const CACHE_TTL_MS = 5 * 60_000;
const profileCache = new Map<string, LoadedProfile>();
const pending = new Map<string, Promise<LoadedProfile>>();
const tabViews = new Map<string, { group: string; sort: RepoSortMode }>();

let active = false;
const settings = definePluginSettings({
    showStars: {
        type: OptionType.BOOLEAN,
        description: "Show repository stars",
        default: true,
    },
    showLanguage: {
        type: OptionType.BOOLEAN,
        description: "Show repository language",
        default: true,
    },
});

function githubConnection(userId: string): GitHubConnection | undefined {
    const profile = equicord.stores.profile(userId);
    return profile?.connected_accounts?.find((account: GitHubConnection & { type: string }) => account.type === "github" && account.name);
}

async function profileRepos(userId: string) {
    const connection = githubConnection(userId);
    if (!connection?.name) return null;
    const key = `${connection.id ?? ""}:${connection.name.toLowerCase()}`;
    let loaded = profileCache.get(key);
    if (!loaded || Date.now() - loaded.fetchedAt >= CACHE_TTL_MS) {
        const request = pending.get(key) ?? loadProfileRepos(connection).catch(() => ({
            username: connection.name, groups: [], totalRepos: 0, fetchedAt: Date.now(), failed: true,
        }));
        pending.set(key, request);
        try {
            loaded = await request;
            if (active && pending.get(key) === request) profileCache.set(key, loaded);
        } finally {
            if (pending.get(key) === request) pending.delete(key);
        }
    }
    return active ? { key, loaded } : null;
}

async function loadProfileRepos(conn: GitHubConnection): Promise<LoadedProfile> {
    const userInfo = await fetchUserInfo(conn.name);
    const canonicalName = userInfo?.username || conn.name;
    // Match upstream: try numeric GitHub user ID first, then fall back to username
    let personalRepos = conn.id ? await fetchReposByUserId(conn.id, 30) : null;
    if (!personalRepos) personalRepos = await fetchReposByUsername(canonicalName, 30);

    const orgs = await fetchUserOrgs(canonicalName);
    const orgReposEntries = await Promise.all(
        orgs.map(async org => [org.login, await fetchOrgRepos(org.login, 30)] as const),
    );
    const orgRepos = Object.fromEntries(orgReposEntries);
    const groups = buildRepoGroups(canonicalName, personalRepos ?? [], orgs, orgRepos, userInfo?.avatarUrl);

    const loaded: LoadedProfile = {
        username: canonicalName,
        totalRepos: userInfo?.totalRepos ?? personalRepos.length,
        groups,
        fetchedAt: Date.now(),
    };
    return loaded;
}

function openUserReposModal(loaded: LoadedProfile) {
    try {
        let activeKey = PERSONAL_GROUP_KEY;
        let sortMode: RepoSortMode = "count";
        const buildBody = (): Equicord.UiNode => {
            const sorted = sortGroups(loaded.groups, sortMode);
            const activeGroup = sorted.find(g => g.key === activeKey) ?? sorted[0];
            const canSort = sorted.length > 2;
            if (!activeGroup) return { type: "text", text: "No public repositories.", color: "muted" };
            const children: Equicord.UiNode[] = [];
            if (sorted.length > 1 || canSort) {
                children.push({
                    type: "row",
                    gap: 8,
                    align: "center",
                    justify: "between",
                    children: [
                        {
                            type: "row",
                            gap: 4,
                            wrap: true,
                            flexGrow: 1,
                            children: sorted.map((group): Equicord.UiNode => ({
                                type: "row",
                                gap: 4,
                                align: "center",
                                paddingX: 8,
                                paddingY: 4,
                                radius: 6,
                                active: group.key === activeGroup.key,
                                action: `group:${group.key}`,
                                children: [
                                    ...(group.avatarUrl ? [{ type: "image", src: group.avatarUrl, size: 16, radius: 8 } as Equicord.UiNode] : []),
                                    { type: "text", text: group.label, size: 13, weight: 500 },
                                    { type: "text", text: String(group.repos.length), size: 12, color: "muted" },
                                ],
                            })),
                        },
                        ...(canSort ? [{
                            type: "button",
                            id: "sort",
                            label: sortMode === "count" ? "Most repos" : "A-Z",
                            tooltip: sortMode === "count" ? "Sorted by repo count. Click to sort A-Z" : "Sorted A-Z. Click to sort by repo count",
                            icon: "icons/ArrowsUpDown.svg",
                            size: "small",
                            action: "sort",
                        } as Equicord.UiNode] : []),
                    ],
                });
            }
            children.push({
                type: "scroll",
                id: "github-repos-list",
                height: 420,
                gap: 8,
                children: activeGroup.repos.map((repo): Equicord.UiNode => {
                    const langColor = getLanguageColor(repo.language);
                    const meta: Equicord.UiNode[] = [];
                    if (settings.store.showLanguage && repo.language) {
                        meta.push({ type: "dot", color: langColor, size: 8 }, { type: "text", text: repo.language, size: 12, color: "muted" });
                    }
                    if (settings.store.showStars) {
                        meta.push({ type: "icon", icon: "icons/Star.svg", size: 12, color: "muted" }, { type: "text", text: (repo.stargazers_count ?? 0).toLocaleString(), size: 12, color: "muted" });
                    }
                    return {
                        type: "row",
                        gap: 12,
                        align: "center",
                        padding: 10,
                        radius: 8,
                        background: "surface",
                        border: true,
                        action: `open:${repo.html_url}`,
                        children: [
                            {
                                type: "row",
                                width: 48,
                                height: 48,
                                radius: 8,
                                background: `${langColor}2b`,
                                align: "center",
                                justify: "center",
                                children: [{ type: "image", src: getLanguageIconUrl(repo.language), size: 28, radius: 0 }],
                            },
                            {
                                type: "stack",
                                gap: 4,
                                flexGrow: 1,
                                children: [
                                    { type: "text", text: repo.name, size: 14, weight: 600 },
                                    ...(repo.description ? [{ type: "text", text: repo.description, size: 13, color: "muted" } as Equicord.UiNode] : []),
                                    ...(meta.length ? [{ type: "row", gap: 4, align: "center", children: meta } as Equicord.UiNode] : []),
                                ],
                            },
                            { type: "icon", icon: "icons/LinkExternalSmall.svg", size: 16, color: "muted" },
                        ],
                    };
                }),
            });
            return { type: "stack", gap: 12, children };
        };
        const modal = openModal({
            title: `${loaded.username}'s GitHub Repositories`,
            size: "lg",
            body: buildBody(),
            footer: [
                { label: "View on GitHub", variant: "secondary", action: "github" },
                { label: "Close", variant: "secondary", action: "close" },
            ],
            onAction(action) {
                if (action === "github") {
                    openExternal?.(`https://github.com/${encodeURIComponent(loaded.username)}?tab=repositories`);
                } else if (action === "close") {
                    modal.close();
                } else if (action === "sort") {
                    sortMode = sortMode === "count" ? "alpha" : "count";
                    modal.update({ body: buildBody() });
                } else if (action.startsWith("group:")) {
                    activeKey = action.slice(6);
                    modal.update({ body: buildBody() });
                } else if (action.startsWith("open:")) {
                    openExternal?.(action.slice(5));
                }
            },
        });
    } catch {
        if (active) showToast?.("Could not load the public GitHub repositories.", "danger");
    }
}

definePlugin({
    name: "GitHubRepos",
    description: "Displays a user's public GitHub repositories in their profile",
    tags: ["Appearance"],
    authors: [EquicordDevs.talhakf, EquicordDevs.Panniku, EquicordDevs.benjii],
    settings,

    renderProfileTab: {
        label: "GitHub",
        priority: 1,
        isVisible: ({ userId }) => !!githubConnection(userId),
        async render({ userId }) {
            const profile = await profileRepos(userId);
            if (!profile) return null;
            if (profile.loaded.failed) return [
                { type: "text", text: "Could not load GitHub repositories.", color: "muted" },
                { type: "button", id: "retry", label: "Retry", action: `retry:${profile.key}` },
            ];
            if (!profile.loaded.groups.length) return { type: "text", text: "No public repositories.", color: "muted" };
            const view = tabViews.get(userId);
            const groups = sortGroups(profile.loaded.groups, view?.sort ?? "count");
            const group = groups.find(g => g.key === view?.group) ?? groups[0];
            const rows: Equicord.UiNode[] = [];
            if (groups.length > 1) {
                const controls = groups.map((g): Equicord.UiNode => ({
                    type: "button", id: g.key, label: `${g.label} (${g.repos.length})`,
                    variant: g === group ? "primary" : "secondary", action: `group:${g.key}`,
                }));
                if (groups.length > 2) {
                    controls.push({
                        type: "button", id: "sort", label: view?.sort === "alpha" ? "A-Z" : "Most repos", action: "sort",
                    });
                }
                rows.push({ type: "row", gap: 4, wrap: true, children: controls });
            }
            for (const repo of group.repos) {
                const meta = [
                    settings.store.showLanguage && repo.language,
                    settings.store.showStars && `★ ${repo.stargazers_count ?? 0}`,
                ].filter(Boolean).join("  ");
                const details: Equicord.UiNode[] = [
                    { type: "text", text: `${group.label}/${repo.name}`, weight: 600 },
                ];
                if (repo.description) details.push({ type: "text", text: repo.description, size: 12, color: "muted" });
                if (meta) details.push({ type: "text", text: meta, size: 12, color: "muted" });
                rows.push({
                    type: "row", gap: 8, action: `open:${repo.html_url}`,
                    children: [
                        ...(settings.store.showLanguage && repo.language
                            ? [{ type: "dot" as const, color: getLanguageColor(repo.language), size: 8 }] : []),
                        { type: "stack", gap: 3, children: details },
                    ],
                });
            }
            rows.push({
                type: "button", id: "github", label: "View on GitHub",
                action: `open:https://github.com/${encodeURIComponent(group.label)}?tab=repositories`,
            });
            return rows;
        },
    },

    renderProfileCollection: {
        priority: 1,
        async render({ user }) {
            const profile = await profileRepos(user.id);
            if (!profile?.loaded.groups.length) return null;
            const { key, loaded } = profile;
            const group = loaded.groups.find(group => group.key === PERSONAL_GROUP_KEY) ?? loaded.groups[0];
            const count = Math.max(loaded.totalRepos, group.repos.length);
            return {
                type: "profile_collection",
                label: "GitHub Repositories",
                action: key,
                count,
                previews: group.repos.slice(0, count === 4 ? 4 : 3).map(({ language }) => {
                    const topic = languageSlug(language);
                    return {
                        src: `https://raw.githubusercontent.com/github/explore/main/topics/${topic}/${topic}.png`,
                        text: language === "Markdown" ? "M↓" : language?.match(/[A-Z]/g)?.join("").slice(0, 2) || language?.slice(0, 2) || "<>",
                        background: getLanguageColor(language),
                    };
                }),
            };
        },
    },

    gateway: {
        "equicord:extension-click"({ slot, owner, action, userId }: Equicord.UiClickEvent) {
            if ((slot !== "profile_collection" && slot !== "profile_tab") || owner !== "GitHubRepos" || !action) return;
            if (action.startsWith("open:https://github.com/")) {
                openExternal?.(action.slice(5));
                return;
            }
            if (slot === "profile_tab") {
                if (!userId) return;
                if (action.startsWith("retry:")) {
                    const key = action.slice(6);
                    if (profileCache.get(key)?.failed) profileCache.delete(key);
                    return;
                }
                const view = tabViews.get(userId) ?? { group: PERSONAL_GROUP_KEY, sort: "count" };
                if (action === "sort") view.sort = view.sort === "count" ? "alpha" : "count";
                else if (action.startsWith("group:")) view.group = action.slice(6);
                else return;
                tabViews.set(userId, view);
                return;
            }
            const loaded = profileCache.get(action);
            if (loaded) openUserReposModal(loaded);
        },
    },

    start() {
        active = true;
    },

    stop() {
        active = false;
        tabViews.clear();
        profileCache.clear();
        pending.clear();
    },
});
