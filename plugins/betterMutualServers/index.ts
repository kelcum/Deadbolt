import { sendGatewayPayload } from "@api/Gateway";
import { GuildStore, UserStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

interface Role {
    id: string;
    name: string;
    position?: number;
    color?: number;
}

interface Member {
    user?: { id: string };
    user_id?: string;
    joined_at?: string;
    roles?: string[];
}

let panel: Equicord.CustomModalHandle | undefined;

function mutualServers(userId: string) {
    if (!userId || userId === UserStore.getCurrentUser()?.id) return [];
    const matches = [];
    for (const guild of GuildStore.getGuilds()) {
        const member: Member | undefined = guild.members?.find((m: Member) => (m.user?.id ?? m.user_id) === userId);
        if (!member || !guild.name) continue;
        const ids = new Set(member.roles);
        const roles: Role[] = (guild.roles ?? []).filter((role: Role) => role.id !== guild.id && ids.has(role.id));
        roles.sort((a, b) => (b.position ?? 0) - (a.position ?? 0));
        const joined = member.joined_at ? Date.parse(member.joined_at) : NaN;
        matches.push({
            name: String(guild.name), roles,
            joined: Number.isFinite(joined) ? new Date(joined).toISOString().slice(0, 10) : undefined,
            icon: guild.icon ? "https://cdn.discordapp.com/icons/" + guild.id + "/" + guild.icon + ".png?size=64" : undefined,
        });
    }
    return matches.sort((a, b) => a.name.localeCompare(b.name));
}

function details(userId: string) {
    const servers = mutualServers(userId);
    if (!servers.length) return;
    const children: Equicord.UiNode[] = servers.map(server => {
        const header: Equicord.UiNode[] = [{ type: "text", text: server.name, weight: 600 }];
        if (server.joined) header.push({ type: "text", text: "Joined " + server.joined, color: "muted" });
        const rows: Equicord.UiNode[] = [{ type: "row", gap: 8, children: header }];
        for (const role of server.roles) {
            const color = role.color ? "#" + role.color.toString(16).padStart(6, "0") : undefined;
            rows.push({ type: "row", gap: 6, children: [
                { type: "dot", size: 8, color },
                { type: "text", text: role.name },
            ] });
        }
        return { type: "stack", gap: 4, children: rows };
    });
    panel?.close();
    const modal = openModal({
        title: "Cached Mutual Servers",
        body: { type: "scroll", id: "mutual-servers", maxHeight: 420, gap: 14, children },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    if (modal.native) panel = modal;
}

function close() {
    panel?.close();
    panel = undefined;
}

interface Member {
    user?: { id: string; };
    user_id?: string;
    joined_at?: string;
    roles?: string[];
}

interface MemberRole {
    id: string;
    name: string;
    position: number;
}

let activeUser = "";
const members = new Map<string, Member>();
const requested = new Set<string>();
let pending: string[] = [];
let timer: number | undefined;

function requestNext() {
    timer = undefined;
    while (pending.length) {
        const guildId = pending.shift()!;
        if (members.has(guildId) || requested.has(guildId)) continue;
        sendGatewayPayload(8, { guild_id: guildId, user_ids: [activeUser], presences: false });
        requested.add(guildId);
        timer = setTimeout(requestNext, 1000);
        return;
    }
}

function memberDetails(guildId: string): string | undefined {
    const guild = GuildStore.getGuild(guildId);
    const member = members.get(guildId) ?? guild?.members?.find((m: Member) => (m.user?.id ?? m.user_id) === activeUser);
    if (!member) return;

    const parts: string[] = [];
    if (member.joined_at) {
        const joined = new Date(member.joined_at);
        if (Number.isFinite(joined.getTime())) parts.push(`Joined ${joined.toISOString().slice(0, 10)}`);
    }
    const ids = new Set(member.roles);
    const roles: MemberRole[] = (guild?.roles ?? []).filter((r: MemberRole) => r.id !== guildId && ids.has(r.id) && r.name);
    roles.sort((a, b) => b.position - a.position);
    parts.push(...roles.slice(0, 2).map(role => role.name));
    if (roles.length > 2) parts.push(`+${roles.length - 2}`);
    return parts.join(" · ");
}

function update(guildId: string, member: Member | undefined) {
    if (!activeUser || !member || (member.user?.id ?? member.user_id) !== activeUser) return;
    members.set(guildId, member);
    equicord.native.setMutualServerDetails?.(activeUser, { [guildId]: memberDetails(guildId) ?? "" });
}

function clear() {
    clearTimeout(timer);
    timer = undefined;
    pending = [];
    requested.clear();
    activeUser = "";
    members.clear();
    equicord.native.setMutualServerDetails?.(null);
}

definePlugin({
    name: "BetterMutualServers",
    description: "Shows roles and join dates for cached mutual servers on profiles.",
    tags: ["Roles", "Servers"],
    authors: [EquicordDevs.Z1xus],
    renderProfileCollection: {
        render({ user }) {
            const servers = mutualServers(user.id);
            if (!servers.length) return null;
            return {
                type: "profile_collection", label: "Cached Mutual Servers", count: servers.length, action: user.id,
                previews: servers.slice(0, 3).map(server => ({ src: server.icon, text: server.name.slice(0, 2) })),
            };
        },
    },
    gateway: {
                "equicord:mutual-servers"({ userId, guildIds }: { userId: string; guildIds: string[]; }) {
            if (activeUser !== userId) {
                members.clear();
                requested.clear();
            }
            activeUser = userId;
            const labels: Record<string, string> = {};
            pending = [];
            for (const id of guildIds) {
                const label = memberDetails(id);
                labels[id] = label ?? "";
                if (label === undefined && !requested.has(id)) pending.push(id);
            }
            equicord.native.setMutualServerDetails?.(userId, labels);
            if (timer === undefined) requestNext();
        },
        READY() { clear(); close(); },
        GUILD_MEMBER_UPDATE(member: Member & { guild_id: string; }) {
            update(member.guild_id, member);
        },
        GUILD_MEMBERS_CHUNK({ guild_id, members }: { guild_id: string; members: Member[]; }) {
            if (!activeUser) return;
            for (const member of members) update(guild_id, member);
        },
        GUILD_MEMBER_LIST_UPDATE({ guild_id, ops }) {
            if (!activeUser) return;
            for (const op of ops ?? []) {
                update(guild_id, op.item?.member);
                for (const item of op.items ?? []) update(guild_id, item.member);
            }
        },

        "equicord:extension-click"({ slot, owner, action }: Equicord.UiClickEvent) {
            if (slot === "profile_collection" && owner === "BetterMutualServers" && action) details(action);
        },
    },
    stop() { clear(); close(); },
});
