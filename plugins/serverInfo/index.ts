import { timestampFromSnowflake } from "../shared/snowflake";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI } = equicord;

const VERIFICATION_LEVELS = ["None", "Low", "Medium", "High", "Highest"] as const;

const settings = definePluginSettings({
    sorting: {
        type: OptionType.SELECT,
        description: "Username or if applicable Display Name",
        options: [
            { label: "Username", value: "username" },
            { label: "Display Name", value: "displayname", default: true },
            { label: "Dont Sort", value: "none" },
        ],
    },
});

const cleanups: (() => void)[] = [];
const ignoredUserIds = new Set<string>();

function syncRelationship(rel: Record<string, any>) {
    const id = rel?.id ? String(rel.id) : "";
    if (!id) return;
    if (rel.user_ignored) ignoredUserIds.add(id);
    else ignoredUserIds.delete(id);
}

function getIgnoredRelationships(): Record<string, any>[] {
    const result: Record<string, any>[] = [];
    for (const id of ignoredUserIds) {
        const rel = stores.relationship(id);
        if (rel) result.push(rel);
        else result.push({ id });
    }
    return result;
}

function safeFormatDateTime(d: Date): string {
    try {
        return d.toLocaleString();
    } catch {
        return d.toISOString();
    }
}

function identifyMember(member: Record<string, any>): string {
    return String(member?.user?.id ?? member?.user_id ?? "");
}

function sortUsers(users: Record<string, any>[]): Record<string, any>[] {
    if (settings.store.sorting === "none") return users;
    const byUsername = settings.store.sorting === "username";
    const key = (user: Record<string, any>) =>
        String((byUsername ? user.username : user.global_name || user.username) || user.id || "");
    return [...users].sort((left, right) => key(left).localeCompare(key(right)));
}

function formatUserName(user: Record<string, any>): string {
    return String(user.global_name || user.username || user.id || "");
}

async function summarizeGuild(guildId: string): Promise<string> {
    const cachedGuild = stores.guild(guildId);
    const isSnowflake = /^\d{17,20}$/.test(guildId);
    if (!cachedGuild && !/^\d+$/.test(guildId)) return `Invalid server ID: ${guildId}`;

    const result = /^\d+$/.test(guildId)
        ? await RestAPI.get({ url: `/guilds/${guildId}`, query: { with_counts: true } }).catch(() => undefined)
        : undefined;
    const guild = result?.body ?? cachedGuild;
    if (!guild) return `Could not load server ${guildId}.`;

    const name = guild.name || guildId;
    const ownerId = guild.owner_id ? String(guild.owner_id) : "";
    let owner = ownerId ? stores.user(ownerId) : undefined;
    if (!owner && ownerId && /^\d+$/.test(ownerId)) {
        const ownerRes = await RestAPI.get({ url: `/users/${ownerId}/profile` }).catch(() => undefined);
        owner = ownerRes?.body?.user ?? ownerRes?.body;
    }
    const ownerName = owner?.global_name || owner?.username;

    const createdAt = isSnowflake
        ? new Date(timestampFromSnowflake(guildId))
        : null;
    const joinedAtRaw = cachedGuild?.joined_at ?? guild.joined_at;
    const joinedAt = joinedAtRaw ? new Date(joinedAtRaw) : null;
    const vanity = guild.vanity_url_code ?? cachedGuild?.vanity_url_code;
    const locale = guild.preferred_locale ?? cachedGuild?.preferred_locale ?? "-";
    const verificationLevel = VERIFICATION_LEVELS[guild.verification_level ?? cachedGuild?.verification_level] ?? "?";
    const boostCount = guild.premium_subscription_count ?? cachedGuild?.premium_subscription_count ?? 0;
    const boostTier = guild.premium_tier ?? cachedGuild?.premium_tier ?? 0;
    const memberCount = cachedGuild?.member_count ?? guild.approximate_member_count;
    const channels = stores.channels(guildId);
    const roles: Record<string, any>[] = guild.roles ?? cachedGuild?.roles ?? [];
    const emojis: Record<string, any>[] = guild.emojis ?? cachedGuild?.emojis ?? [];
    const stickers: Record<string, any>[] = guild.stickers ?? cachedGuild?.stickers ?? [];

    const members: Record<string, any>[] = Array.isArray(cachedGuild?.members) ? cachedGuild.members : [];
    const memberIds = new Set(members.map(identifyMember).filter(Boolean));

    const relationshipSummary = (relationships: Record<string, any>[]) => {
        const matched = relationships
            .filter(rel => memberIds.has(String(rel.id)))
            .map(rel => stores.user(String(rel.id)) ?? rel.user ?? rel);
        const sorted = sortUsers(matched);
        return sorted.length
            ? `(${sorted.length}) ${sorted.slice(0, 15).map(formatUserName).filter(Boolean).join(", ")}${sorted.length > 15 ? ` +${sorted.length - 15} more` : ""}`
            : "None";
    };

    const meId = stores.me()?.id ? String(stores.me()!.id) : "";
    const allGuilds = stores.guilds();
    const mutualMembers: Array<{ user: Record<string, any>; count: number; }> = [];
    for (const uid of memberIds) {
        if (!uid || uid === meId) continue;
        let mutualCount = 0;
        for (const g of allGuilds) {
            const gMembers: any[] = Array.isArray(g?.members) ? g.members : [];
            if (gMembers.some(m => identifyMember(m) === uid)) mutualCount++;
        }
        if (mutualCount > 1) {
            mutualMembers.push({ user: stores.user(uid) ?? { id: uid }, count: mutualCount });
        }
    }
    mutualMembers.sort((a, b) => b.count - a.count);
    if (settings.store.sorting !== "none") {
        const byUsername = settings.store.sorting === "username";
        const key = (u: Record<string, any>) =>
            String((byUsername ? u.username : u.global_name || u.username) || u.id || "");
        mutualMembers.sort((a, b) => key(a.user).localeCompare(key(b.user)));
    }
    const mutualSummary = mutualMembers.length
        ? `(${mutualMembers.length}) ${mutualMembers.slice(0, 10).map(m => `${formatUserName(m.user)} (${m.count})`).join(", ")}${mutualMembers.length > 10 ? ` +${mutualMembers.length - 10} more` : ""}`
        : "None";

    const ignoredSummary = relationshipSummary(getIgnoredRelationships());

    return [
        `${name} (${guildId})`,
        guild.description || "",
        `Server Owner: ${ownerName ? `${ownerName} (${ownerId})` : ownerId || "Unknown"}`,
        `Created At: ${createdAt ? `${safeFormatDateTime(createdAt)} (${createdAt.toISOString().slice(0, 10)})` : "-"}`,
        `Joined At: ${joinedAt && !Number.isNaN(joinedAt.getTime()) ? safeFormatDateTime(joinedAt) : "-"}`,
        `Vanity Link: ${vanity ? `discord.gg/${vanity}` : "-"}`,
        `Preferred Locale: ${locale}`,
        `Verification Level: ${verificationLevel}`,
        `Server Boosts: ${boostCount} (Level ${boostTier})`,
        `Members: ${memberCount ?? "Unknown"}${cachedGuild?.member_count == null && memberCount != null ? " (approximate)" : ""}`,
        `Channels: ${channels.length}`,
        `Roles: ${Math.max(0, roles.length - 1)}`,
        `Emojis: ${emojis.length} | Stickers: ${stickers.length}`,
        `Friends: ${relationshipSummary(stores.friends())}`,
        `Mutual Users: ${mutualSummary}`,
        `Blocked Users: ${relationshipSummary(stores.blocked())}`,
        `Ignored Users: ${ignoredSummary}`,
    ].filter(Boolean).join("\n");
}

async function openGuildInfoModal(guildId: string): Promise<void> {
    const cachedGuild = stores.guild(guildId);
    const isSnowflake = /^\d{17,20}$/.test(guildId);
    if (!cachedGuild && !/^\d+$/.test(guildId)) {
        ui.modals.alert("Server Info", `Invalid server ID: ${guildId}`);
        return;
    }

    const result = /^\d+$/.test(guildId)
        ? await RestAPI.get({ url: `/guilds/${guildId}`, query: { with_counts: true } }).catch(() => undefined)
        : undefined;
    const guild = result?.body ?? cachedGuild;
    if (!guild) {
        ui.modals.alert("Server Info", `Could not load server ${guildId}.`);
        return;
    }

    const name = String(guild.name || guildId);
    const ownerId = guild.owner_id ? String(guild.owner_id) : "";
    let owner = ownerId ? stores.user(ownerId) : undefined;
    if (!owner && ownerId && /^\d+$/.test(ownerId)) {
        const ownerRes = await RestAPI.get({ url: `/users/${ownerId}/profile` }).catch(() => undefined);
        owner = ownerRes?.body?.user ?? ownerRes?.body;
    }
    const ownerName = owner?.global_name || owner?.username || ownerId || "Unknown";

    const createdAt = isSnowflake
        ? new Date(timestampFromSnowflake(guildId))
        : null;
    const joinedAtRaw = cachedGuild?.joined_at ?? guild.joined_at;
    const joinedAt = joinedAtRaw ? new Date(joinedAtRaw) : null;
    const vanity = guild.vanity_url_code ?? cachedGuild?.vanity_url_code;
    const locale = guild.preferred_locale ?? cachedGuild?.preferred_locale ?? "-";
    const verificationLevel = VERIFICATION_LEVELS[guild.verification_level ?? cachedGuild?.verification_level] ?? "?";
    const boostCount = guild.premium_subscription_count ?? cachedGuild?.premium_subscription_count ?? 0;
    const boostTier = guild.premium_tier ?? cachedGuild?.premium_tier ?? 0;
    const memberCount = cachedGuild?.member_count ?? guild.approximate_member_count;
    const channels = stores.channels(guildId);
    const roles: Record<string, any>[] = guild.roles ?? cachedGuild?.roles ?? [];
    const emojis: Record<string, any>[] = guild.emojis ?? cachedGuild?.emojis ?? [];
    const stickers: Record<string, any>[] = guild.stickers ?? cachedGuild?.stickers ?? [];

    const members: Record<string, any>[] = Array.isArray(cachedGuild?.members) ? cachedGuild.members : [];
    const memberIds = new Set(members.map(identifyMember).filter(Boolean));

    const matchRelationships = (rels: Record<string, any>[]) =>
        sortUsers(
            rels
                .filter(rel => memberIds.has(String(rel.id)))
                .map(rel => stores.user(String(rel.id)) ?? rel.user ?? rel),
        );

    const friendsList = matchRelationships(stores.friends());
    const blockedList = matchRelationships(stores.blocked());
    const ignoredList = matchRelationships(getIgnoredRelationships());

    const meId = stores.me()?.id ? String(stores.me()!.id) : "";
    const allGuilds = stores.guilds();
    const mutualMembers: Array<{ user: Record<string, any>; count: number; }> = [];
    for (const uid of memberIds) {
        if (!uid || uid === meId) continue;
        let mutualCount = 0;
        for (const g of allGuilds) {
            const gMembers: any[] = Array.isArray(g?.members) ? g.members : [];
            if (gMembers.some(m => identifyMember(m) === uid)) mutualCount++;
        }
        if (mutualCount > 1) {
            mutualMembers.push({ user: stores.user(uid) ?? { id: uid }, count: mutualCount });
        }
    }
    mutualMembers.sort((a, b) => b.count - a.count);

    type TabId = "info" | "friends" | "mutual" | "blocked" | "ignored";
    let currentTab: TabId = "info";

    const statField = (label: string, value: string): Equicord.UiNode => ({
        type: "stack",
        gap: 2,
        flexGrow: 1,
        children: [
            { type: "text", text: label, size: 12, weight: 600, color: "muted" },
            { type: "text", text: value, size: 14, color: "text" },
        ],
    });

    const renderUserList = (users: Record<string, any>[], emptyText: string, extra?: (u: Record<string, any>) => string): Equicord.UiNode => {
        if (!users.length) {
            return {
                type: "stack",
                align: "center",
                paddingY: 36,
                children: [{ type: "text", text: emptyText, size: 14, color: "muted" }],
            };
        }
        return {
            type: "scroll",
            id: `si-users-${currentTab}`,
            height: 340,
            gap: 4,
            paddingY: 4,
            children: users.map(u => {
                const uid = String(u.id ?? "");
                const uname = formatUserName(u);
                const sub = extra ? extra(u) : (u.username && u.username !== uname ? `@${u.username}` : uid);
                return {
                    type: "row",
                    align: "center",
                    gap: 10,
                    paddingX: 10,
                    paddingY: 6,
                    radius: 6,
                    hover: true,
                    children: [
                        { type: "avatar", userId: uid, name: uname, size: 32 },
                        {
                            type: "stack",
                            gap: 1,
                            flexGrow: 1,
                            children: [
                                { type: "text", text: uname, size: 14, weight: 600, color: "text" },
                                { type: "text", text: sub, size: 12, color: "muted" },
                            ],
                        },
                    ],
                };
            }),
        };
    };

    const buildBody = (): Equicord.UiNode => {
        const tabContent: Equicord.UiNode = currentTab === "info"
            ? {
                type: "scroll",
                id: "si-info-scroll",
                height: 340,
                gap: 12,
                paddingY: 6,
                children: [
                    ...(guild.description
                        ? [{ type: "text", text: String(guild.description), size: 13, color: "muted" } as Equicord.UiNode]
                        : []),
                    {
                        type: "row",
                        align: "center",
                        gap: 10,
                        padding: 10,
                        radius: 8,
                        background: "surface",
                        border: true,
                        children: [
                            { type: "avatar", userId: ownerId, name: ownerName, size: 36 },
                            {
                                type: "stack",
                                gap: 2,
                                flexGrow: 1,
                                children: [
                                    { type: "text", text: "Server Owner", size: 12, weight: 600, color: "muted" },
                                    { type: "text", text: ownerId ? `${ownerName} (${ownerId})` : ownerName, size: 14, weight: 600, color: "text" },
                                ],
                            },
                        ],
                    },
                    {
                        type: "row",
                        gap: 16,
                        children: [
                            statField("Created At", createdAt ? safeFormatDateTime(createdAt) : "-"),
                            statField("Joined At", joinedAt && !Number.isNaN(joinedAt.getTime()) ? safeFormatDateTime(joinedAt) : "-"),
                        ],
                    },
                    {
                        type: "row",
                        gap: 16,
                        children: [
                            statField("Vanity Link", vanity ? `discord.gg/${vanity}` : "-"),
                            statField("Preferred Locale", String(locale)),
                        ],
                    },
                    {
                        type: "row",
                        gap: 16,
                        children: [
                            statField("Verification Level", String(verificationLevel)),
                            statField("Server Boosts", `${boostCount} (Level ${boostTier})`),
                        ],
                    },
                    {
                        type: "row",
                        gap: 16,
                        children: [
                            statField("Members", `${memberCount ?? "Unknown"}${cachedGuild?.member_count == null && memberCount != null ? " (approx)" : ""}`),
                            statField("Channels", String(channels.length)),
                        ],
                    },
                    {
                        type: "row",
                        gap: 16,
                        children: [
                            statField("Roles", String(Math.max(0, roles.length - 1))),
                            statField("Emojis & Stickers", `${emojis.length} Emojis · ${stickers.length} Stickers`),
                        ],
                    },
                ],
            }
            : currentTab === "friends"
                ? renderUserList(friendsList, "No friends in this server.")
                : currentTab === "mutual"
                    ? renderUserList(
                        mutualMembers.map(m => ({ ...m.user, _mutualCount: m.count })),
                        "No cached mutual members in this server.",
                        u => `${u._mutualCount} mutual servers`,
                    )
                    : currentTab === "blocked"
                        ? renderUserList(blockedList, "No blocked users in this server.")
                        : renderUserList(ignoredList, "No ignored users in this server.");

        return {
            type: "stack",
            gap: 12,
            children: [
                {
                    type: "tabs",
                    active: currentTab,
                    action: "tab",
                    items: [
                        { id: "info", label: "Server Info" },
                        { id: "friends", label: `Friends (${friendsList.length})` },
                        { id: "mutual", label: `Mutual (${mutualMembers.length})` },
                        { id: "blocked", label: `Blocked (${blockedList.length})` },
                        { id: "ignored", label: `Ignored (${ignoredList.length})` },
                    ],
                },
                tabContent,
            ],
        };
    };

    const modal = ui.modals.open({
        title: name,
        size: "lg",
        body: buildBody(),
        onAction(action) {
            if (action.startsWith("tab:")) {
                const next = action.slice(4) as TabId;
                if (next !== currentTab) {
                    currentTab = next;
                    modal.update({ body: buildBody() });
                }
            }
        },
    });
}

definePlugin({
    name: "ServerInfo",
    description: "Allows you to view info about a server",
    tags: ["Servers", "Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Z1xus", id: "377450600797044746" },
    ],
    settings,

    start() {
        const openForEvent = async (event: Equicord.UiClickEvent) => {
            const guildId = event.guildId
                || (event.channelId && stores.channel(event.channelId)?.guild_id)
                || "";
            if (!guildId) {
                ui.modals.alert("Server Info", "No server selected.");
                return;
            }
            await openGuildInfoModal(guildId);
        };
        for (const navId of ["guild-context", "guild-header-popout"] as const) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    id: "vc-server-info",
                    label: "Server Info",
                    after: ["Privacy Settings", "Edit Server Profile", "Notification Settings"],
                    onClick: openForEvent,
                }),
            );
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        ignoredUserIds.clear();
    },

    gateway: {
        READY(data: { relationships?: Record<string, any>[]; }) {
            ignoredUserIds.clear();
            if (Array.isArray(data?.relationships)) {
                for (const rel of data.relationships) syncRelationship(rel);
            }
        },
        RELATIONSHIP_ADD(rel: Record<string, any>) {
            syncRelationship(rel);
        },
        RELATIONSHIP_UPDATE(rel: Record<string, any>) {
            syncRelationship(rel);
        },
        RELATIONSHIP_REMOVE(rel: { id?: string; }) {
            if (rel?.id) ignoredUserIds.delete(String(rel.id));
        },
    },

    commands: [
        {
            name: "serverinfo",
            description: "Display summary information about a server",
            usage: "/serverinfo [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                if (!guildId || (!/^\d+$/.test(guildId) && !stores.guild(guildId))) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /serverinfo <guildId>");
                    return { cancel: true };
                }
                void summarizeGuild(guildId).then(summary => messages.sendBotMessage(ctx.channelId, summary));
                return { cancel: true };
            },
        },
    ],
});
