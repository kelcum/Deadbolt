const { OptionType, definePlugin, definePluginSettings, stores, messages, RestAPI, gateway } = equicord;

const settings = definePluginSettings({
    sortByAffinity: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Whether to sort implicit relationships by their affinity to you.",
        restartNeeded: true,
    },
});

const localScores = new Map<string, number>();
const apiAffinities = new Map<string, { affinity: number; communicationRank: number; }>();
const resolvedUsers = new Map<string, string>();
let fetchingAffinities = false;

function requestMissingAffinityUsers() {
    const me = stores.me();
    const toRequest: string[] = [];
    for (const uid of apiAffinities.keys()) {
        if ((me?.id && uid === me.id) || hasExplicitRelationship(uid)) continue;
        if (!stores.user(uid) && !resolvedUsers.has(uid)) {
            toRequest.push(uid);
        }
    }
    if (!toRequest.length) return;
    const guildIds = stores.guilds().map(g => String(g?.id ?? "")).filter(Boolean);
    if (!guildIds.length) return;
    const nonce = `ir-${Date.now().toString(36)}`;
    // OP 8 Request Guild Members allows up to 100 user IDs per request (matches upstream)
    for (const guildId of guildIds) {
        for (let i = 0; i < toRequest.length; i += 100) {
            gateway.send(8, {
                guild_id: guildId,
                user_ids: toRequest.slice(i, i + 100),
                presences: true,
                nonce,
            });
        }
    }
}

function hasExplicitRelationship(userId: string): boolean {
    const rel = stores.relationship(userId);
    return Boolean(rel && Number(rel.type) > 0);
}

async function fetchDiscordAffinities() {
    if (fetchingAffinities) return;
    fetchingAffinities = true;
    try {
        const res = await RestAPI.get<{
            user_affinities?: Array<{ user_id?: string; other_user_id?: string; affinity?: number; communication_rank?: number; }>;
        }>({ url: "/users/@me/affinities/users" });
        const list = res.body?.user_affinities;
        if (Array.isArray(list)) {
            apiAffinities.clear();
            for (let i = 0; i < list.length; i++) {
                const entry = list[i];
                const uid = String(entry?.user_id ?? entry?.other_user_id ?? "");
                if (!uid) continue;
                apiAffinities.set(uid, {
                    affinity: typeof entry.affinity === "number" ? entry.affinity : 0,
                    communicationRank: typeof entry.communication_rank === "number" ? entry.communication_rank : i + 1,
                });
            }
            requestMissingAffinityUsers();
        }
    } catch {
        // Offline or REST unavailable; fall back to local gateway activity scores
    } finally {
        fetchingAffinities = false;
    }
}

function getImplicitUsers(): Array<{ uid: string; name: string; score: number; rank?: number; source: "api" | "chat"; }> {
    const me = stores.me();
    const seen = new Set<string>();
    const results: Array<{ uid: string; name: string; score: number; rank?: number; source: "api" | "chat"; }> = [];

    for (const [uid, info] of apiAffinities.entries()) {
        if ((me?.id && uid === me.id) || hasExplicitRelationship(uid)) continue;
        seen.add(uid);
        const u = stores.user(uid);
        results.push({
            uid,
            name: u?.global_name || u?.username || resolvedUsers.get(uid) || uid,
            score: info.affinity,
            rank: info.communicationRank,
            source: "api",
        });
    }

    for (const [uid, score] of localScores.entries()) {
        if (seen.has(uid) || (me?.id && uid === me.id) || hasExplicitRelationship(uid)) continue;
        const u = stores.user(uid);
        results.push({
            uid,
            name: u?.global_name || u?.username || uid,
            score,
            source: "chat",
        });
    }

    if (settings.store.sortByAffinity) {
        results.sort((a, b) => {
            if (a.source === "api" && b.source === "api") {
                return (a.rank ?? Number.MAX_SAFE_INTEGER) - (b.rank ?? Number.MAX_SAFE_INTEGER) || b.score - a.score;
            }
            if (a.source !== b.source) return a.source === "api" ? -1 : 1;
            return b.score - a.score;
        });
    } else {
        results.sort((a, b) => a.name.localeCompare(b.name));
    }

    return results;
}

definePlugin({
    name: "ImplicitRelationships",
    description: "Shows your implicit relationships in the Friends tab.",
    tags: ["Friends", "Servers"],
    authors: [{ name: "Dolfies", id: "852892297661906993" }],
    settings,

    start() {
        if (stores.me()?.id) void fetchDiscordAffinities();
    },

    stop() {
        localScores.clear();
        apiAffinities.clear();
        resolvedUsers.clear();
        fetchingAffinities = false;
    },

    gateway: {
        READY() {
            void fetchDiscordAffinities();
        },
        GUILD_MEMBERS_CHUNK(data: { members?: Array<{ user?: { id?: string; username?: string; global_name?: string; }; }>; }) {
            if (!Array.isArray(data?.members)) return;
            for (const m of data.members) {
                const u = m?.user;
                if (typeof u?.id === "string" && (u.global_name || u.username)) {
                    resolvedUsers.set(u.id, u.global_name || u.username || u.id);
                }
            }
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const uid = data?.author?.id ? String(data.author.id) : "";
            const me = stores.me();
            if (!uid || (me?.id && uid === me.id)) return;
            const weight = data.guild_id ? 1 : 3;
            localScores.set(uid, (localScores.get(uid) ?? 0) + weight);
        },
    },

    commands: [
        {
            name: "affinity",
            description: "Show top implicit user affinities tracked from Discord & chat",
            usage: "/affinity",
            execute(ctx) {
                const top = getImplicitUsers().slice(0, 15);
                if (!top.length) {
                    void fetchDiscordAffinities();
                    messages.sendBotMessage(ctx.channelId, "No implicit relationship scores recorded yet.");
                    return { cancel: true };
                }
                const lines = top.map((entry, i) => {
                    const detail = entry.source === "api"
                        ? `affinity: ${entry.score.toFixed(2)}, rank #${entry.rank ?? i + 1}`
                        : `chat score: ${entry.score}`;
                    return `${i + 1}. ${entry.name} (${detail})`;
                });
                messages.sendBotMessage(
                    ctx.channelId,
                    `Implicit relationships (${settings.store.sortByAffinity ? "sorted by affinity" : "alphabetical"}):\n${lines.join("\n")}`,
                );
                return { cancel: true };
            },
        },
    ],
});
