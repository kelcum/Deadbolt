import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { openModal, showAlert } from "@utils/modal";
import { openUserProfile } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { timestampFromSnowflake } from "../shared/snowflake";

const VERIFICATION_LEVELS = ["None", "Low", "Medium", "High", "Highest"] as const;

const patchGuildContextMenu: NavContextMenuPatchCallback = (children, { guildId, navId }) => {
    if (!guildId) return;
    findGroupChildrenByChildId("privacy", children)?.push({
        id: "vc-server-info",
        label: "Server Info",
        icon: navId === "guild-header-popout" ? "icons/CircleInformation.svg" : undefined,
        onClick: () => openGuildInfoModal(guildId),
    });
};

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
        const rel = RelationshipStore.getRelationship(id);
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

async function openGuildInfoModal(guildId: string): Promise<void> {
    const cachedGuild = GuildStore.getGuild(guildId);
    const isSnowflake = /^\d{17,20}$/.test(guildId);
    if (!cachedGuild && !/^\d+$/.test(guildId)) {
        showAlert("Server Info", `Invalid server ID: ${guildId}`);
        return;
    }

    const result = /^\d+$/.test(guildId)
        ? await RestAPI.get({ url: `/guilds/${guildId}`, query: { with_counts: true } }).catch(() => undefined)
        : undefined;
    const guild = result?.body ?? cachedGuild;
    if (!guild) {
        showAlert("Server Info", `Could not load server ${guildId}.`);
        return;
    }

    const name = String(guild.name || guildId);
    const ownerId = guild.owner_id ? String(guild.owner_id) : "";
    let owner = ownerId ? UserStore.getUser(ownerId) : undefined;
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
    const channels = ChannelStore.getChannels(guildId);
    const roles: Record<string, any>[] = guild.roles ?? cachedGuild?.roles ?? [];
    const icon: string | undefined = guild.icon ?? cachedGuild?.icon;
    const banner: string | undefined = guild.banner ?? cachedGuild?.banner;
    const iconUrl = icon && `https://cdn.discordapp.com/icons/${guildId}/${icon}.${icon.startsWith("a_") ? "gif" : "webp"}?size=512`;
    const bannerUrl = banner && `https://cdn.discordapp.com/banners/${guildId}/${banner}.${banner.startsWith("a_") ? "gif" : "webp"}?size=1024`;

    const members: Record<string, any>[] = Array.isArray(cachedGuild?.members) ? cachedGuild.members : [];
    const memberIds = new Set(members.map(identifyMember).filter(Boolean));

    const matchRelationships = (rels: Record<string, any>[]) =>
        sortUsers(
            rels
                .filter(rel => memberIds.has(String(rel.id)))
                .map(rel => UserStore.getUser(String(rel.id)) ?? rel.user ?? rel),
        );

    const friendsList = matchRelationships(RelationshipStore.getFriends());
    const blockedList = matchRelationships(RelationshipStore.getBlocked());
    const ignoredList = matchRelationships(getIgnoredRelationships());

    const meId = UserStore.getCurrentUser()?.id ? String(UserStore.getCurrentUser()!.id) : "";
    const shared = new Map<string, Record<string, any>[]>();
    for (const g of GuildStore.getGuilds()) {
        if (!Array.isArray(g?.members)) continue;
        for (const member of g.members) {
            const uid = identifyMember(member);
            if (!uid || uid === meId || !memberIds.has(uid)) continue;
            const guilds = shared.get(uid) ?? [];
            if (guilds.at(-1)?.id !== g.id) guilds.push(g);
            shared.set(uid, guilds);
        }
    }
    const mutualMembers = [...shared]
        .filter(([, guilds]) => guilds.length > 1)
        .sort(([, a], [, b]) => b.length - a.length)
        .map(([id]) => UserStore.getUser(id) ?? { id });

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

    const renderUserList = (users: Record<string, any>[], emptyText: string): Equicord.UiNode => {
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
                const mutual = currentTab === "mutual" ? shared.get(uid) : undefined;
                const sub = u.username && u.username !== uname ? `@${u.username}` : uid;
                const icons: Equicord.UiNode[] = [];
                for (const g of mutual?.slice(0, 3) ?? []) {
                    const src = g.icon ? `https://cdn.discordapp.com/icons/${g.id}/${g.icon}.${g.icon.startsWith("a_") ? "gif" : "webp"}?size=32` : undefined;
                    icons.push({ type: "avatar", name: g.name || g.id, src, size: 20 });
                }
                if (mutual && mutual.length > 3) icons.push({ type: "text", text: "+" + (mutual.length - 3), size: 12 });
                return {
                    type: "row",
                    align: "center",
                    gap: 10,
                    paddingX: 10,
                    paddingY: 6,
                    radius: 6,
                    hover: true,
                    action: `user:${uid}`,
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
                        ...icons,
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
                    ...(bannerUrl ? [{ type: "row", action: "banner", children: [{ type: "image", src: bannerUrl, height: 334, radius: 0 }] } as Equicord.UiNode] : []),
                    {
                        type: "row",
                        align: "center",
                        gap: 10,
                        padding: 10,
                        radius: 8,
                        background: "surface",
                        action: ownerId ? `user:${ownerId}` : undefined,
                        border: true,
                        children: [
                            { type: "avatar", userId: ownerId, name: ownerName, size: 36 },
                            {
                                type: "stack",
                                gap: 2,
                                flexGrow: 1,
                                children: [
                                    { type: "text", text: "Server Owner", size: 12, weight: 600, color: "muted" },
                                    ownerId
                                        ? { type: "user_mention", userId: ownerId, name: ownerName }
                                        : { type: "text", text: ownerName, size: 14, weight: 600, color: "text" },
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
                            statField("Channels", String(channels.length)),
                            statField("Roles", String(Math.max(0, roles.length - 1))),
                        ],
                    },
                ],
            }
            : currentTab === "friends"
                ? renderUserList(friendsList, "No friends in this server.")
                : currentTab === "mutual"
                    ? renderUserList(mutualMembers, "No cached mutual members in this server.")
                    : currentTab === "blocked"
                        ? renderUserList(blockedList, "No blocked users in this server.")
                        : renderUserList(ignoredList, "No ignored users in this server.");

        return {
            type: "stack",
            gap: 12,
            children: [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        iconUrl
                            ? { type: "row", action: "icon", children: [{ type: "image", src: iconUrl, size: 48, radius: 0 }] }
                            : {
                                type: "stack",
                                width: 48,
                                height: 48,
                                radius: 24,
                                align: "center",
                                justify: "center",
                                background: "surface",
                                children: [{ type: "text", text: name.replace(/'s /g, " ").replace(/\w+/g, w => w[0]).replace(/\s/g, ""), size: 14, weight: 600 }],
                            },
                        {
                            type: "stack",
                            gap: 2,
                            flexGrow: 1,
                            children: [
                                { type: "text", text: name, size: 20, weight: 600 },
                                ...(guild.description ? [{ type: "text", text: String(guild.description), size: 14, color: "muted" } as Equicord.UiNode] : []),
                            ],
                        },
                    ],
                },
                {
                    type: "tabs",
                    active: currentTab,
                    action: "tab",
                    items: [
                        { id: "info", label: "Server Info" },
                        { id: "friends", label: `Friends (${friendsList.length})` },
                        { id: "mutual", label: `Mutual Users (${mutualMembers.length})` },
                        { id: "blocked", label: `Blocked Users (${blockedList.length})` },
                        { id: "ignored", label: `Ignored Users (${ignoredList.length})` },
                    ],
                },
                tabContent,
            ],
        };
    };

    const modal = openModal({
        size: "lg",
        body: buildBody(),
        onAction(action) {
            if (action.startsWith("user:")) {
                openUserProfile?.(action.slice(5));
                return;
            }
            const src = action === "icon" ? iconUrl : action === "banner" ? bannerUrl : undefined;
            if (src) {
                openModal({
                    title: name,
                    size: "lg",
                    body: { type: "image", src: src.replace(/size=\d+$/, "size=2048"), height: action === "icon" ? 512 : 384 },
                });
                return;
            }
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
    searchTerms: ["guild", "info", "ServerProfile"],
    authors: [Devs.Ven, Devs.Nuckyz, EquicordDevs.Z1xus],
    isVencord: true,
    isModified: true,
    settings,

    contextMenus: {
        "guild-context": patchGuildContextMenu,
        "guild-header-popout": patchGuildContextMenu,
    },

    stop() {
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
});
