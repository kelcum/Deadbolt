import { addMemberListItem, updateMemberListItem } from "@api/MemberList";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore, PresenceStore, SelectedChannelStore, VoiceStateStore } from "@api/Stores";
import { Devs, PermissionsBits } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    toolTip: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Show member count on the server tooltip",
        default: true,
        restartNeeded: true,
    },
    memberList: {
        type: OptionType.BOOLEAN,
        description: "Show member count in the member list",
        default: true,
        restartNeeded: true,
    },
    voiceActivity: {
        type: OptionType.BOOLEAN,
        description: "Show voice activity with member count in the member list",
        default: true,
        onChange: () => refreshLabel(),
    },
});

const ICON = "icons/Friends.svg";
const VOICE_ICON = "icons/VoiceNormal.svg";
const counts = new Map<string, { online?: number; total?: number }>();
const guildSlotCleanups = new Map<string, () => void>();
const channelCounts = new Map<string, Map<string, number>>();
const threads = new Map<string, { guildId: string; members: Map<string, boolean> }>();
let hasMemberListSlot = false;
let activeGuildId: string | undefined;
let activeChannelId: string | undefined;

function resolveActiveGuildId(): string | undefined {
    const chId = activeChannelId ?? SelectedChannelStore.getChannelId();
    if (chId) {
        const gid = ChannelStore.getChannel(chId)?.guild_id;
        if (typeof gid === "string" && gid) {
            activeGuildId = gid;
            return gid;
        }
    }
    return activeGuildId;
}

let formatter: Intl.NumberFormat | null = null;
function formatCount(value?: number): string {
    if (value === undefined || !Number.isFinite(value)) return "?";
    try {
        formatter ??= new Intl.NumberFormat();
        return formatter.format(value);
    } catch {
        return String(value);
    }
}

function getCounts(guildId: string) {
    const guild = GuildStore.getGuild(guildId);
    const live = counts.get(guildId);
    const total: number | undefined = live?.total ?? guild?.member_count ?? undefined;
    const channelId = activeChannelId ?? SelectedChannelStore.getChannelId();
    const thread = channelId ? threads.get(channelId) : undefined;
    const scoped = thread?.guildId === guildId
        ? [...thread.members.values()].filter(Boolean).length
        : channelId ? channelCounts.get(guildId)?.get(channelId) : undefined;
    const online = scoped ?? live?.online ?? (typeof guild?.approximate_presence_count === "number" ? guild.approximate_presence_count : undefined);
    const voice = settings.store.voiceActivity && guildId === resolveActiveGuildId() ? countVoice(guildId) : 0;
    return { total, online, voice };
}

function countVoice(guildId: string): number {
    const occupied = new Map<string, number>();
    for (const { guild_id, channel_id } of VoiceStateStore.getVoiceStates()) {
        if (guild_id === guildId && channel_id) occupied.set(channel_id, (occupied.get(channel_id) ?? 0) + 1);
    }
    let sum = 0;
    for (const [id, count] of occupied) {
        const channel = ChannelStore.getChannel(id);
        if ((channel?.type === 2 || channel?.type === 13) && PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)) sum += count;
    }
    return sum;
}

function addThreadMembers(members: Map<string, boolean>, added: Record<string, any>[]) {
    for (const entry of added) {
        const id = entry?.user_id ?? entry?.member?.user?.id;
        if (!id) continue;
        const presence = entry.presence === undefined ? PresenceStore.getPresence(id) : entry.presence;
        members.set(id, ["online", "idle", "dnd"].includes(presence?.status));
    }
}

function buildGuildMemberListMeta(guildId: string): Omit<Equicord.UiSlotMeta, "onClick"> {
    const { online, total, voice } = getCounts(guildId);
    const voiceText = voice > 0 ? ` · ${formatCount(voice)} in voice` : "";
    const children: Equicord.UiNode[] = [
        { type: "notice", icon: ICON, text: `${formatCount(online)} online` },
        { type: "text", text: `${formatCount(total)} total`, color: "muted" },
    ];
    if (settings.store.voiceActivity && voice > 0) {
        children.push({ type: "notice", icon: VOICE_ICON, text: formatCount(voice) });
    }
    return {
        icon: ICON,
        label: "Member Count",
        tooltip: `${formatCount(online)} online · ${formatCount(total)} members${voiceText}`,
        guildId,
        node: {
            type: "row",
            gap: 4,
            wrap: true,
            children,
        },
    };
}

function syncGuildSlot(guildId: string): void {
    if (!hasMemberListSlot || !guildId) return;
    const slotId = `member-count-${guildId}`;
    const meta = buildGuildMemberListMeta(guildId);
    if (guildSlotCleanups.has(guildId)) {
        updateMemberListItem(slotId, meta, guildId);
    } else {
        const remove = addMemberListItem(
            slotId,
            meta,
            guildId,
        );
        guildSlotCleanups.set(guildId, remove);
    }
}

function removeGuildSlot(guildId: string): void {
    const slotId = `member-count-${guildId}`;
    if (guildSlotCleanups.has(guildId)) {
        updateMemberListItem(slotId, { label: "Member Count", tooltip: "" }, guildId);
        guildSlotCleanups.get(guildId)?.();
        guildSlotCleanups.delete(guildId);
    }
}

function clearGuildSlots(): void {
    for (const guildId of [...guildSlotCleanups.keys()]) {
        removeGuildSlot(guildId);
    }
}

function refreshLabel(targetGuildId?: string): void {
    if (!hasMemberListSlot) return;
    if (targetGuildId) {
        syncGuildSlot(targetGuildId);
        return;
    }
    const current = resolveActiveGuildId();
    if (current) syncGuildSlot(current);
    for (const gid of guildSlotCleanups.keys()) {
        if (gid !== current) syncGuildSlot(gid);
    }
}

definePlugin({
    name: "MemberCount",
    description: "Shows the number of online members, total members, and users in voice channels on the server - in the member list and tooltip.",
    tags: ["Servers", "Utility"],
    authors: [Devs.Ven, Devs.Commandtechno, Devs.Apexo],
    isVencord: true,
    settings,

    start() {
        if (settings.store.memberList) {
            hasMemberListSlot = true;
            for (const g of GuildStore.getGuilds()) {
                if (typeof g?.id !== "string" || !g.id) continue;
                const total = typeof g.member_count === "number" ? g.member_count : undefined;
                const online = typeof g.approximate_presence_count === "number" ? g.approximate_presence_count : undefined;
                if (total !== undefined || online !== undefined) {
                    counts.set(g.id, { online, total });
                }
                syncGuildSlot(g.id);
            }
            const current = resolveActiveGuildId();
            if (current) syncGuildSlot(current);
        }
    },

    stop() {
        clearGuildSlots();
        channelCounts.clear();
        threads.clear();
        activeChannelId = undefined;
        hasMemberListSlot = false;
        activeGuildId = undefined;
        counts.clear();
    },

    gateway: {
        "equicord:channel-select"({ channelId, guildId }) {
            const previous = activeGuildId;
            activeChannelId = channelId;
            activeGuildId = guildId ?? ChannelStore.getChannel(channelId)?.guild_id;
            if (previous && previous !== activeGuildId) refreshLabel(previous);
            if (activeGuildId) refreshLabel(activeGuildId);
        },
        READY(data: { guilds?: Record<string, any>[] }) {
            counts.clear();
            channelCounts.clear();
            threads.clear();
            activeChannelId = undefined;
            activeGuildId = undefined;
            clearGuildSlots();
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    const guildId = typeof g?.id === "string" ? g.id : "";
                    if (!guildId) continue;
                    const total = typeof g.member_count === "number" ? g.member_count : undefined;
                    const online = typeof g.approximate_presence_count === "number" ? g.approximate_presence_count : undefined;
                    if (total !== undefined || online !== undefined) {
                        counts.set(guildId, { online, total });
                    }
                    syncGuildSlot(guildId);
                }
            }
            const current = resolveActiveGuildId();
            if (current) syncGuildSlot(current);
        },
        GUILD_CREATE(data) {
            const guildId = data?.id;
            if (!guildId) return;
            const current = counts.get(guildId);
            const total = typeof data.member_count === "number" ? data.member_count : current?.total;
            const online = typeof data.approximate_presence_count === "number" ? data.approximate_presence_count : current?.online;
            if (total !== undefined || online !== undefined) {
                counts.set(guildId, { online, total });
            }
            refreshLabel(guildId);
        },
        GUILD_MEMBER_LIST_UPDATE(data) {
            const guildId = data?.guild_id ?? data?.guildId;
            if (!guildId) return;
            const groups: { id: string; count: number }[] = Array.isArray(data.groups) ? data.groups : [];
            const current = counts.get(guildId);
            const grouped = groups.length && groups.every(group => group?.id !== "unknown" && Number.isFinite(group?.count))
                ? groups.reduce((sum, group) => sum + (group.id === "offline" ? 0 : group.count), 0)
                : undefined;
            const channelId = data.channel_id ?? data.channelId;
            if (channelId) {
                const list = channelCounts.get(guildId) ?? new Map<string, number>();
                const online = grouped ?? data.online_count;
                if (Number.isFinite(online)) list.set(channelId, online);
                else if (groups.length) list.delete(channelId);
                channelCounts.set(guildId, list);
            } else {
                const online = typeof data.online_count === "number" ? data.online_count : grouped ?? current?.online;
                const total = typeof data.member_count === "number" ? data.member_count : current?.total;
                counts.set(guildId, { online, total });
            }
            refreshLabel(guildId);
        },
        THREAD_MEMBER_LIST_UPDATE({ guild_id, thread_id, members }) {
            if (!guild_id || !thread_id || !Array.isArray(members)) return;
            const list = new Map<string, boolean>();
            addThreadMembers(list, members);
            threads.delete(thread_id);
            if (threads.size >= 64) threads.delete(threads.keys().next().value!);
            threads.set(thread_id, { guildId: guild_id, members: list });
            refreshLabel(guild_id);
        },
        THREAD_MEMBERS_UPDATE({ id, added_members, removed_member_ids }) {
            const thread = threads.get(id);
            if (!thread) return;
            if (Array.isArray(added_members)) addThreadMembers(thread.members, added_members);
            if (Array.isArray(removed_member_ids)) {
                for (const userId of removed_member_ids) thread.members.delete(userId);
            }
            refreshLabel(thread.guildId);
        },
        PRESENCE_UPDATE({ user, status }) {
            if (!user?.id || !status || !threads.size) return;
            const online = ["online", "idle", "dnd"].includes(status);
            const current = activeChannelId ?? SelectedChannelStore.getChannelId();
            for (const [id, thread] of threads) {
                if (!thread.members.has(user.id) || thread.members.get(user.id) === online) continue;
                thread.members.set(user.id, online);
                if (id === current) refreshLabel(thread.guildId);
            }
        },
        THREAD_DELETE({ id, guild_id }) {
            if (threads.delete(id)) refreshLabel(guild_id);
        },
        ONLINE_GUILD_MEMBER_COUNT_UPDATE(data) {
            const guildId = data?.guild_id ?? data?.guildId;
            if (!guildId || typeof data?.count !== "number") return;
            const current = counts.get(guildId);
            counts.set(guildId, { online: data.count, total: current?.total });
            refreshLabel(guildId);
        },
        GUILD_UPDATE(data) {
            if (typeof data?.id === "string") refreshLabel(data.id);
        },
        GUILD_MEMBER_ADD(data) {
            const guildId = data?.guild_id;
            if (!guildId) return;
            const current = counts.get(guildId);
            if (typeof current?.total === "number") {
                counts.set(guildId, { online: current.online, total: current.total + 1 });
                refreshLabel(guildId);
            }
        },
        GUILD_MEMBER_REMOVE(data) {
            const guildId = data?.guild_id;
            if (!guildId) return;
            const current = counts.get(guildId);
            if (typeof current?.total === "number") {
                counts.set(guildId, { online: current.online, total: Math.max(0, current.total - 1) });
                refreshLabel(guildId);
            }
        },
        VOICE_STATE_UPDATE(data) {
            if (data?.guild_id && data.guild_id === resolveActiveGuildId() && settings.store.voiceActivity) {
                refreshLabel(data.guild_id);
            }
        },
        GUILD_DELETE(data) {
            const guildId = typeof data?.id === "string" ? data.id : "";
            if (!guildId) return;
            counts.delete(guildId);
            channelCounts.delete(guildId);
            for (const [id, thread] of threads) {
                if (thread.guildId === guildId) threads.delete(id);
            }
            removeGuildSlot(guildId);
            if (guildId === activeGuildId) {
                activeGuildId = undefined;
            }
        },
    },
});
