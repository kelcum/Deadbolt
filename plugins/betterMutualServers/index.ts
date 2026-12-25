import { sendGatewayPayload } from "@api/Gateway";
import { GuildStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import definePlugin from "@utils/types";

interface Member {
    user?: { id: string; };
    user_id?: string;
    joined_at?: string;
    roles?: string[];
}

interface Role {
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

function details(guildId: string): string | undefined {
    const guild = GuildStore.getGuild(guildId);
    const member = members.get(guildId) ?? guild?.members?.find((m: Member) => (m.user?.id ?? m.user_id) === activeUser);
    if (!member) return;

    const parts: string[] = [];
    if (member.joined_at) {
        const joined = new Date(member.joined_at);
        if (Number.isFinite(joined.getTime())) parts.push(`Joined ${joined.toISOString().slice(0, 10)}`);
    }
    const ids = new Set(member.roles);
    const roles: Role[] = (guild?.roles ?? []).filter((r: Role) => r.id !== guildId && ids.has(r.id) && r.name);
    roles.sort((a, b) => b.position - a.position);
    parts.push(...roles.slice(0, 2).map(role => role.name));
    if (roles.length > 2) parts.push(`+${roles.length - 2}`);
    return parts.join(" · ");
}

function update(guildId: string, member: Member | undefined) {
    if (!activeUser || !member || (member.user?.id ?? member.user_id) !== activeUser) return;
    members.set(guildId, member);
    equicord.native.setMutualServerDetails?.(activeUser, { [guildId]: details(guildId) ?? "" });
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
    description: "Shows roles and join dates in the Mutual Servers list.",
    tags: ["Roles", "Servers"],
    authors: [EquicordDevs.Z1xus],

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
                const label = details(id);
                labels[id] = label ?? "";
                if (label === undefined && !requested.has(id)) pending.push(id);
            }
            equicord.native.setMutualServerDetails?.(userId, labels);
            if (timer === undefined) requestNext();
        },
        READY: clear,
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
    },

    stop: clear,
});
