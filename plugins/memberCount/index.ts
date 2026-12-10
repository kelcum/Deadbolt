const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

const settings = definePluginSettings({
    toolTip: {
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

const detailsButton: Equicord.UiNode = {
    type: "button",
    id: "details",
    label: "Details",
    tooltip: "Show server member count details",
    icon: "icons/CircleInformation.svg",
    size: "small",
    action: "details",
};
const ICON = "icons/Friends.svg";
const VOICE_ICON = "icons/VoiceNormal.svg";
const counts = new Map<string, { online?: number; total?: number }>();
const guildSlotCleanups = new Map<string, () => void>();
const cleanups: (() => void)[] = [];
let hasMemberListSlot = false;
let activeGuildId: string | undefined;

function resolveActiveGuildId(): string | undefined {
    const chId = (stores as { activeChannelId?: () => string | null | undefined }).activeChannelId?.();
    if (chId) {
        const gid = stores.channel(chId)?.guild_id;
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
    const guild = stores.guild(guildId);
    const live = counts.get(guildId);
    const total: number | undefined = live?.total ?? guild?.member_count ?? undefined;
    const online = live?.online ?? (typeof guild?.approximate_presence_count === "number" ? guild.approximate_presence_count : undefined);
    const voice = settings.store.voiceActivity
        ? stores.channels(guildId)
            .filter(channel => channel.type === 2 || channel.type === 13)
            .reduce((sum, channel) => sum + stores.voiceChannelUsers(channel.id).length, 0)
        : 0;
    return { total, online, voice };
}

function describe(guildId: string, includeVoice = settings.store.voiceActivity): string {
    const { online, total, voice } = getCounts(guildId);
    const voiceText = includeVoice && voice > 0 ? ` · ${formatCount(voice)} in voice` : "";
    return `${formatCount(online)} online · ${formatCount(total)} members${voiceText}`;
}

function buildGuildMemberListMeta(guildId: string): Omit<Equicord.UiSlotMeta, "onClick"> {
    const { online, total, voice } = getCounts(guildId);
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
        tooltip: describe(guildId),
        guildId,
        node: {
            type: "row",
            gap: 4,
            wrap: true,
            children: [...children, detailsButton],
        },
    };
}

function syncGuildSlot(guildId: string): void {
    if (!hasMemberListSlot || !guildId) return;
    const slotId = `member-count-${guildId}`;
    const meta = buildGuildMemberListMeta(guildId);
    if (guildSlotCleanups.has(guildId)) {
        ui.memberList.update(slotId, meta, guildId);
    } else {
        const remove = ui.memberList.add(
            slotId,
            {
                ...meta,
                onClick(event) {
                    const gid = (event.channelId && stores.channel(event.channelId)?.guild_id) || event.guildId || guildId;
                    if (!gid) return;
                    activeGuildId = gid;
                    syncGuildSlot(gid);
                    ui.modals.alert(stores.guild(gid)?.name || "Member Count", describe(gid));
                },
            },
            guildId,
        );
        guildSlotCleanups.set(guildId, remove);
    }
}

function removeGuildSlot(guildId: string): void {
    const slotId = `member-count-${guildId}`;
    if (guildSlotCleanups.has(guildId)) {
        ui.memberList.update(slotId, { label: "Member Count", tooltip: "", node: detailsButton }, guildId);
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
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Commandtechno", id: "296776625432035328" },
        { name: "Apexo", id: "228548952687902720" },
    ],
    settings,

    start() {
        if (settings.store.memberList) {
            hasMemberListSlot = true;
            for (const g of stores.guilds()) {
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
        if (settings.store.toolTip) {
            cleanups.push(
                ui.contextMenus.add("guild-context", {
                    id: "vc-member-count-guild",
                    icon: ICON,
                    label: "Member Count",
                    onClick(event) {
                        const guildId = event.guildId || resolveActiveGuildId();
                        if (!guildId) return;
                        ui.modals.alert(stores.guild(guildId)?.name || "Member Count", describe(guildId, false));
                    },
                }),
            );
        }
    },

    stop() {
        clearGuildSlots();
        while (cleanups.length) cleanups.pop()?.();
        hasMemberListSlot = false;
        activeGuildId = undefined;
        counts.clear();
    },

    gateway: {
        READY(data: { guilds?: Record<string, any>[] }) {
            counts.clear();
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
            const guildId = data?.guild_id;
            if (!guildId) return;
            const groups: { id: string; count: number }[] = Array.isArray(data.groups) ? data.groups : [];
            const current = counts.get(guildId);
            const online = typeof data.online_count === "number"
                ? data.online_count
                : groups.length && groups[0].id !== "unknown" && groups.every(group => typeof group.count === "number")
                    ? groups.reduce((sum, group) => sum + (group.id === "offline" ? 0 : group.count), 0)
                    : current?.online;
            const total = typeof data.member_count === "number" ? data.member_count : current?.total;
            counts.set(guildId, { online, total });
            activeGuildId = guildId;
            refreshLabel(guildId);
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
            if (typeof data?.guild_id === "string" && settings.store.voiceActivity) {
                refreshLabel(data.guild_id);
            }
        },
        GUILD_DELETE(data) {
            const guildId = typeof data?.id === "string" ? data.id : "";
            if (!guildId) return;
            counts.delete(guildId);
            removeGuildSlot(guildId);
            if (guildId === activeGuildId) {
                activeGuildId = undefined;
            }
        },
    },

    commands: [
        {
            name: "membercount",
            description: "Show online, total, and in-voice member counts for a server",
            usage: "/membercount [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id;
                const guild = guildId ? stores.guild(guildId) : undefined;
                messages.sendBotMessage(
                    ctx.channelId,
                    guild ? `${guild.name || guildId} · ${describe(guildId)}` : "Usage: /membercount [guildId]",
                );
                return { cancel: true };
            },
        },
    ],
});
