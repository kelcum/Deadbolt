const { definePlugin, ui, stores, messages, native, RestAPI, gateway, styles } = equicord;

const STYLE_CSS = `
.vc-bms-line {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    color: var(--text-muted);
}
.vc-bms-role {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
}
.vc-bms-dot {
    flex-shrink: 0;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background-color: var(--text-muted);
}
`;

interface CachedMember {
    roles: string[];
    joinedAt?: string;
}

const memberCache = new Map<string, CachedMember>(); // `${guildId}:${userId}`
const requestedMembers = new Set<string>();
const pendingChunks = new Map<string, Array<() => void>>();
const cleanups: (() => void)[] = [];

function memberKey(guildId: string, userId: string): string {
    return `${guildId}:${userId}`;
}

function storeMember(guildId: string, m: any): void {
    const uid = String(m?.user?.id ?? m?.user_id ?? "");
    if (!guildId || !uid) return;
    const key = memberKey(guildId, uid);
    memberCache.set(key, {
        roles: Array.isArray(m.roles) ? m.roles.map(String) : [],
        joinedAt: typeof m.joined_at === "string" ? m.joined_at : undefined,
    });
    const waiters = pendingChunks.get(key);
    if (waiters) {
        pendingChunks.delete(key);
        for (const resolve of waiters) resolve();
    }
}

function requestMissingMember(guildId: string, userId: string): Promise<void> {
    const key = memberKey(guildId, userId);
    if (memberCache.has(key)) return Promise.resolve();

    return new Promise<void>(resolve => {
        const timer = setTimeout(() => {
            const list = pendingChunks.get(key);
            if (list) {
                const next = list.filter(fn => fn !== finish);
                if (next.length) pendingChunks.set(key, next);
                else pendingChunks.delete(key);
            }
            resolve();
        }, 600);

        const finish = () => {
            clearTimeout(timer);
            resolve();
        };

        const list = pendingChunks.get(key) ?? [];
        list.push(finish);
        pendingChunks.set(key, list);

        if (!requestedMembers.has(key)) {
            requestedMembers.add(key);
            try {
                // Gateway Op 8: REQUEST_GUILD_MEMBERS
                gateway.send(8, { guild_id: guildId, user_ids: [userId], limit: 1 });
            } catch {
                finish();
            }
        }
    });
}

function formatJoinDate(iso?: string): string {
    if (!iso) return "";
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return String(iso).slice(0, 10);
    return d.toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
}

async function getMutualServerLines(userId: string): Promise<string[]> {
    const lines: string[] = [];
    let mutualGuilds: Set<string> | undefined;
    try {
        const { body } = await RestAPI.get<{ mutual_guilds?: { id: string; }[]; }>({
            url: `/users/${userId}/profile`,
            query: { with_mutual_guilds: true },
        });
        if (Array.isArray(body?.mutual_guilds)) {
            mutualGuilds = new Set(body.mutual_guilds.map(g => String(g.id)));
        }
    } catch {
        // Cached memberships are still available offline.
    }

    const candidateGuilds = stores.guilds().filter(g => !mutualGuilds || mutualGuilds.has(String(g.id)));

    const missingRequests: Promise<void>[] = [];
    for (const guild of candidateGuilds) {
        const guildId = String(guild.id);
        const members: any[] = Array.isArray(guild?.members) ? guild.members : [];
        const found = members.find(x => String(x?.user?.id ?? x?.user_id ?? "") === userId);
        if (found) {
            storeMember(guildId, found);
        } else if (mutualGuilds && !memberCache.has(memberKey(guildId, userId))) {
            missingRequests.push(requestMissingMember(guildId, userId));
        }
    }
    if (missingRequests.length) {
        await Promise.all(missingRequests);
    }

    for (const guild of candidateGuilds) {
        const guildId = String(guild.id);
        const cached = memberCache.get(memberKey(guildId, userId));
        if (!cached) {
            if (mutualGuilds) lines.push(`• ${guild.name || guildId}`);
            continue;
        }
        const roleIdSet = new Set(cached.roles);
        const sortedRoles = (Array.isArray(guild.roles) ? [...guild.roles] : [])
            .filter((r: any) => r?.id && roleIdSet.has(String(r.id)))
            .sort((a: any, b: any) => Number(b?.position ?? 0) - Number(a?.position ?? 0));

        const shown = sortedRoles.slice(0, 2).map((r: any) => String(r.name ?? r.id));
        const hiddenRoles = sortedRoles.slice(2).map((r: any) => String(r.name ?? r.id));
        const hiddenLabel = hiddenRoles.length > 0
            ? ` (+${hiddenRoles.length}: ${hiddenRoles.slice(0, 5).join(", ")}${hiddenRoles.length > 5 ? ", ..." : ""})`
            : "";
        const roleLabel = sortedRoles.length
            ? `${shown.join(", ")}${hiddenLabel}`
            : "No roles";
        const joinedStr = formatJoinDate(cached.joinedAt);
        const meta = joinedStr ? `Joined ${joinedStr} · ${roleLabel}` : roleLabel;
        lines.push(`• ${guild.name || guildId} — ${meta}`);
    }
    return lines;
}

definePlugin({
    name: "BetterMutualServers",
    description: "Shows roles and join dates in the Mutual Servers list.",
    tags: ["Roles", "Servers"],
    authors: [{ name: "Z1xus", id: "377450600797044746" }],

    start() {
        cleanups.push(
            styles.register("better-mutual-servers", STYLE_CSS),
            ui.profileSections.add("better-mutual-servers", {
                icon: "icons/Server.svg",
                label: "Mutual Servers (Roles & Join Dates)",
                tooltip: "View roles and join dates in shared servers",
                async onClick(event) {
                    const userId = event.userId || stores.me()?.id || "";
                    if (!userId) {
                        native.showToast?.("No user selected to inspect mutual servers.", "warning");
                        return;
                    }
                    const user = stores.user(userId);
                    const displayName = user?.global_name || user?.username || userId;
                    const lines = await getMutualServerLines(userId);
                    if (!lines.length) {
                        native.showToast?.(`No mutual servers found for ${displayName}.`, "info");
                        return;
                    }
                    ui.modals.alert(
                        `Mutual Servers — ${displayName} (${lines.length})`,
                        lines.join("\n"),
                    );
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        for (const waiters of pendingChunks.values()) {
            for (const fn of waiters) fn();
        }
        pendingChunks.clear();
        requestedMembers.clear();
        memberCache.clear();
    },

    gateway: {
        READY() {
            requestedMembers.clear();
        },
        GUILD_MEMBERS_CHUNK(data: { guild_id?: string; members?: any[]; }) {
            if (!data?.guild_id || !Array.isArray(data.members)) return;
            for (const m of data.members) storeMember(String(data.guild_id), m);
        },
        GUILD_MEMBER_ADD(data: any) {
            if (data?.guild_id) storeMember(String(data.guild_id), data);
        },
        GUILD_MEMBER_UPDATE(data: any) {
            if (data?.guild_id) storeMember(String(data.guild_id), data);
        },
        GUILD_MEMBER_REMOVE(data: { guild_id?: string; user?: { id?: string; }; user_id?: string; }) {
            const guildId = data?.guild_id ? String(data.guild_id) : "";
            const uid = String(data?.user?.id ?? data?.user_id ?? "");
            if (!guildId || !uid) return;
            const key = memberKey(guildId, uid);
            memberCache.delete(key);
            requestedMembers.delete(key);
        },
    },

    commands: [
        {
            name: "mutuals",
            description: "List cached mutual servers (and join date / role count) for a user",
            usage: "/mutuals <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /mutuals <userId>");
                    return { cancel: true };
                }
                void getMutualServerLines(userId)
                    .then(lines => {
                        messages.sendBotMessage(
                            ctx.channelId,
                            lines.length ? `Mutual servers for ${userId}:\n${lines.join("\n")}` : `No mutual servers found for ${userId}.`,
                        );
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `Failed to load mutual servers for ${userId}.`);
                    });
                return { cancel: true };
            },
        },
    ],
});
