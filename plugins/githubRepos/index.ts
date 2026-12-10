import { getLanguageColor } from "./colors";
import { fetchOrgRepos, fetchReposByUserId, fetchReposByUsername, fetchUserInfo, fetchUserOrgs } from "./githubApi";
import { GitHubConnection, GitHubRepo, RepoGroup, RepoSortMode } from "./types";
import { buildRepoGroups, PERSONAL_GROUP_KEY, sortGroups } from "./utils";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, RestAPI } = equicord;

interface LoadedProfile {
    username: string;
    totalRepos: number;
    groups: RepoGroup[];
    fetchedAt: number;
}

const CACHE_TTL_MS = 5 * 60_000;
const profileCache = new Map<string, LoadedProfile>();

let active = false;
const cleanups: (() => void)[] = [];

function syncSectionMeta() {
    if (!active) return;
    ui.profileSections.update("github-repos", {
        showStars: settings.store.showStars,
        showLanguage: settings.store.showLanguage,
    });
}

const settings = definePluginSettings({
    showStars: {
        type: OptionType.BOOLEAN,
        description: "Show repository stars",
        default: true,
        onChange: syncSectionMeta,
    },
    showLanguage: {
        type: OptionType.BOOLEAN,
        description: "Show repository language",
        default: true,
        onChange: syncSectionMeta,
    },
});

function formatRepoLines(repos: GitHubRepo[], includeUrl = false): string[] {
    return repos.map(r => {
        const stars = settings.store.showStars ? ` ★${(r.stargazers_count ?? 0).toLocaleString()}` : "";
        const lang = settings.store.showLanguage && r.language ? ` [${r.language} ${getLanguageColor(r.language)}]` : "";
        const fork = r.fork ? " (fork)" : "";
        const desc = r.description ? ` — ${r.description}` : "";
        const url = includeUrl && r.html_url ? `\n  ${r.html_url}` : "";
        return `• ${r.name}${fork}${lang}${stars}${desc}${url}`;
    });
}

async function resolveGithubConnection(userId: string, guildId?: string): Promise<GitHubConnection | undefined> {
    if (!userId) return;
    const response = await RestAPI.get<{ connected_accounts?: { type: string; id?: string; name: string; }[]; }>({
        url: `/users/${userId}/profile`,
        query: guildId ? { guild_id: guildId } : undefined,
    });
    const acc = response.body?.connected_accounts?.find(account => account.type === "github");
    if (!acc?.name) return;
    return { id: acc.id, name: acc.name };
}

async function loadProfileRepos(conn: GitHubConnection): Promise<LoadedProfile> {
    const cacheKey = `${conn.id ?? ""}:${conn.name.toLowerCase()}`;
    const cached = profileCache.get(cacheKey);
    if (cached && Date.now() - cached.fetchedAt < CACHE_TTL_MS) {
        return cached;
    }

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
    profileCache.set(cacheKey, loaded);
    return loaded;
}

function formatProfileSummary(loaded: LoadedProfile, sortMode: RepoSortMode = "count"): string {
    const sorted = sortGroups(loaded.groups, sortMode);
    if (!sorted.length) return "No public repositories.";

    const sections: string[] = [];
    for (const group of sorted) {
        if (group.key === PERSONAL_GROUP_KEY) {
            sections.push(`${group.label} (${group.repos.length} shown):`, ...formatRepoLines(group.repos.slice(0, 10)));
        } else {
            sections.push(`\nOrg · ${group.label} (${group.repos.length} repos):`, ...formatRepoLines(group.repos.slice(0, 5)));
        }
    }
    return sections.join("\n");
}

async function openUserReposModal(userId: string, guildId?: string) {
    try {
        const conn = await resolveGithubConnection(userId, guildId);
        if (!active) return;
        if (!conn) {
            native.showToast?.("This profile has no public GitHub connection.", "info");
            return;
        }
        const loaded = await loadProfileRepos(conn);
        if (!active) return;
        syncSectionMeta();
        ui.modals.confirm({
            title: `${loaded.username}'s GitHub Repositories (${loaded.totalRepos})`,
            body: formatProfileSummary(loaded, "count"),
            confirmText: "View on GitHub",
            onConfirm() {
                native.openExternal?.(`https://github.com/${encodeURIComponent(loaded.username)}?tab=repositories`);
            },
        });
    } catch {
        if (active) native.showToast?.("Could not load the public GitHub repositories.", "danger");
    }
}

definePlugin({
    name: "GitHubRepos",
    description: "Displays a user's public GitHub repositories in their profile",
    tags: ["Appearance"],
    authors: [
        { name: "talhakf", id: "1140716160560676976" },
        { name: "Panniku", id: "703634705152606318" },
        { name: "Benjii", id: "463702169443368970" },
    ],
    settings,

    start() {
        active = true;
        cleanups.push(
            ui.profileSections.add("github-repos", {
                icon: "icons/AngleBrackets.svg",
                label: "GitHub Repositories",
                tooltip: "View public GitHub repositories",
                showStars: settings.store.showStars,
                showLanguage: settings.store.showLanguage,
                onClick(event) {
                    const userId = event.userId || stores.me()?.id || "";
                    void openUserReposModal(userId, event.guildId);
                },
            }),
            ui.contextMenus.add("user-context", {
                id: "vc-github-repos",
                label: "View GitHub Repositories",
                icon: "icons/AngleBrackets.svg",
                onClick(event) {
                    const userId = event.userId || "";
                    if (!userId) {
                        native.showToast?.("No user selected.", "warning");
                        return;
                    }
                    void openUserReposModal(userId, event.guildId);
                },
            }),
        );
    },

    stop() {
        active = false;
        while (cleanups.length) cleanups.pop()?.();
        profileCache.clear();
    },

    commands: [
        {
            name: "ghrepos",
            description: "List top public GitHub repositories for a GitHub username or Discord user",
            usage: "/ghrepos <username|@user|userId> [alpha|count|org:<name>]",
            execute(ctx) {
                const rawTarget = (ctx.args[0] || "").trim();
                if (!rawTarget) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /ghrepos <githubUsername|@user|userId> [alpha|count|org:<name>]");
                    return { cancel: true };
                }

                const modeArg = (ctx.args[1] || "").trim();
                const sortMode: RepoSortMode = modeArg.toLowerCase() === "alpha" ? "alpha" : "count";
                const orgFilter = modeArg.toLowerCase().startsWith("org:") ? modeArg.slice(4).trim().toLowerCase() : "";
                const snowflakeMatch = rawTarget.match(/^<@!?(\d{17,20})>$|^(\d{17,20})$/);

                const run = async () => {
                    let conn: GitHubConnection | undefined;
                    if (snowflakeMatch) {
                        const discordUserId = snowflakeMatch[1] || snowflakeMatch[2];
                        const guildId = stores.channel(ctx.channelId)?.guild_id;
                        conn = await resolveGithubConnection(discordUserId, guildId);
                        if (!active) return;
                        if (!conn) {
                            messages.sendBotMessage(ctx.channelId, `User ${discordUserId} has no public GitHub connection.`);
                            return;
                        }
                    } else {
                        conn = { name: rawTarget };
                    }

                    const loaded = await loadProfileRepos(conn);
                    if (!active) return;
                    const sorted = sortGroups(loaded.groups, sortMode);
                    if (orgFilter) {
                        const matched = sorted.find(g => g.label.toLowerCase() === orgFilter);
                        if (!matched) {
                            messages.sendBotMessage(ctx.channelId, `No public repositories found for organization '${orgFilter}' under ${loaded.username}.`);
                            return;
                        }
                        messages.sendBotMessage(
                            ctx.channelId,
                            `GitHub repos for ${matched.label} (${matched.repos.length}):\n${formatRepoLines(matched.repos.slice(0, 8), true).join("\n")}`,
                        );
                        return;
                    }

                    if (!sorted.length) {
                        messages.sendBotMessage(ctx.channelId, `No public GitHub repos found for ${loaded.username}.`);
                        return;
                    }
                    messages.sendBotMessage(
                        ctx.channelId,
                        `GitHub repos for ${loaded.username} (${loaded.totalRepos} total):\n${formatProfileSummary(loaded, sortMode)}`,
                    );
                };

                void run().catch(() => {
                    if (active) messages.sendBotMessage(ctx.channelId, `GitHubRepos: failed to fetch repos for ${rawTarget}.`);
                });
                return { cancel: true };
            },
        },
    ],
});
