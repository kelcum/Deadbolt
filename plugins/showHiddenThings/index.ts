import { refreshMessageDecorations } from "@api/MessageDecorations";
import { isPluginEnabled } from "@api/PluginManager";
import { addServerListElement } from "@api/ServerList";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const badges = new Map<string, () => void>();
const timeouts = new Map<string, number>();
let timer: number | undefined;

function syncInvites(guild: Record<string, any>) {
    const features = guild.properties?.features ?? guild.features;
    if (!guild.id || !Array.isArray(features)) return;
    if (settings.store.showInvitesPaused && features.includes("INVITES_DISABLED")) {
        if (!badges.has(guild.id)) {
            badges.set(guild.id, addServerListElement("invites-paused-" + guild.id, {
                position: "guild", icon: "icons/Link.svg", tooltip: "Invites paused", badgeColor: "#b54545",
            }, guild.id));
        }
    } else {
        badges.get(guild.id)?.();
        badges.delete(guild.id);
    }
}

function syncMember(guildId: string, member: Record<string, any>) {
    const id = member?.user?.id ?? member?.user_id;
    if (!guildId || !id || !("communication_disabled_until" in member)) return;
    const key = guildId + ":" + id;
    const until = Date.parse(member.communication_disabled_until);
    if (timeouts.size >= 4096) timeouts.delete(timeouts.keys().next().value!);
    timeouts.set(key, Number.isFinite(until) ? until : 0);
}

function scheduleExpiry() {
    clearTimeout(timer);
    const now = Date.now();
    let next = Infinity;
    for (const until of timeouts.values()) if (until > now) next = Math.min(next, until);
    if (Number.isFinite(next)) {
        timer = setTimeout(() => {
            refreshMessageDecorations();
            scheduleExpiry();
        }, Math.min(2147483647, next - now + 1));
    }
}

function syncGuild(guild: Record<string, any>) {
    syncInvites(guild);
    for (const member of guild.members ?? []) {
        if (member?.communication_disabled_until) syncMember(guild.id, member);
    }
}

function clear() {
    clearTimeout(timer);
    for (const remove of badges.values()) remove();
    badges.clear();
    timeouts.clear();
}

const settings = definePluginSettings({
    showTimeouts: {
        type: OptionType.BOOLEAN,
        description: "Show member timeout icons in chat.",
        default: true,
        restartNeeded: true,
    },
    showInvitesPaused: {
        type: OptionType.BOOLEAN,
        description: "Show the invites paused tooltip in the server list.",
        default: true,
        restartNeeded: true,
    },
    showModView: {
        type: OptionType.BOOLEAN,
        description: "Show cached member details in the user menu.",
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "ShowHiddenThings",
    description: "Shows timeouts, paused invites and cached member details.",
    authors: [Devs.Dolfies],
    searchTerms: ["ShowTimeouts", "ShowInvitesPaused", "ShowModView", "DisableDiscoveryFilters"],
    isVencord: true,
    tags: ["Servers", "Utility"],
    settings,

    start() {
        for (const guild of GuildStore.getGuilds()) syncGuild(guild);
        scheduleExpiry();
    },

    stop: clear,

    renderMessageDecoration({ message, channel }) {
        if (!settings.store.showTimeouts || !message.author?.id || isPluginEnabled("ShowTimeoutDuration")) return null;
        const guildId = message.guild_id ?? channel?.guild_id;
        if (!guildId) return null;
        const key = guildId + ":" + message.author.id;
        if (!timeouts.has(key) && message.member?.communication_disabled_until) {
            syncMember(guildId, { ...message.member, user: message.author });
            scheduleExpiry();
        }
        const until = timeouts.get(key);
        return until && until > Date.now()
            ? { type: "icon", icon: "icons/Clock.svg", color: "danger", size: 16, tooltip: "Timed out until " + new Date(until).toLocaleString() }
            : null;
    },

    contextMenus: {
        "user-context"(children, ctx) {
            const id = ctx.userId;
            const guildId = ctx.guildId ?? (ctx.channelId && ChannelStore.getChannel(ctx.channelId)?.guild_id);
            if (!settings.store.showModView || !guildId || !id) return;
            const guild = GuildStore.getGuild(guildId);
            const member = guild?.members?.find((m: any) => (m.user?.id ?? m.user_id) === id);
            if (!guild || !member) return;
            children.push([{
                id: "member-details",
                label: "Member Details",
                icon: "icons/CircleInformation.svg",
                onClick() {
                    const user = UserStore.getUser(id) ?? member.user;
                    const roles = (guild.roles ?? []).filter((r: any) => member.roles?.includes(r.id));
                    roles.sort((a: any, b: any) => b.position - a.position);
                    const until = timeouts.get(guildId + ":" + id);
                    openModal({
                        title: member.nick || user?.global_name || user?.username || id,
                        body: { type: "stack", gap: 8, children: [
                            { type: "text", text: "Joined " + (member.joined_at ? new Date(member.joined_at).toLocaleString() : "Unknown") },
                            { type: "text", text: "Highest role: " + (roles[0]?.name || "@everyone") },
                            { type: "text", text: "Timeout: " + (until && until > Date.now() ? new Date(until).toLocaleString() : "None") },
                        ] },
                    });
                },
            }]);
        },
    },

    gateway: {
        READY(data: Record<string, any>) {
            clear();
            for (const guild of data.guilds ?? []) syncGuild(guild);
            scheduleExpiry();
        },
        GUILD_CREATE(guild: Record<string, any>) {
            syncGuild(guild);
            scheduleExpiry();
        },
        GUILD_UPDATE: syncInvites,
        GUILD_DELETE({ id }: { id: string; }) {
            badges.get(id)?.();
            badges.delete(id);
            for (const key of timeouts.keys()) if (key.startsWith(id + ":")) timeouts.delete(key);
            scheduleExpiry();
        },
        GUILD_MEMBER_UPDATE(member: Record<string, any>) {
            if (!("communication_disabled_until" in member)) return;
            syncMember(member.guild_id, member);
            scheduleExpiry();
            refreshMessageDecorations();
        },
    },
});
