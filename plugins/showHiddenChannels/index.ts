import { timestampFromSnowflake } from "../shared/snowflake";

const { OptionType, definePlugin, definePluginSettings, stores, messages, ui, native } = equicord;

const VIEW_CHANNEL = 1n << 10n;
const ADMINISTRATOR = 1n << 3n;
const CHANNEL_FLAG_REQUIRE_TAG = 1 << 4;
const CHANNEL_FLAG_IS_SPOILER_CHANNEL = 1 << 16;
const CHANNEL_FLAG_OBFUSCATED = 1 << 17;

const CHANNEL_TYPE_NAMES: Record<number, string> = {
    0: "Text",
    5: "Announcement",
    15: "Forum",
    16: "Media",
    2: "Voice",
    13: "Stage",
};

const FORUM_LAYOUT_NAMES: Record<number, string> = {
    0: "Not set",
    1: "List",
    2: "Gallery",
};

const FORUM_SORT_ORDER_NAMES: Record<number, string> = {
    0: "Latest activity",
    1: "Creation date",
};

const VIDEO_QUALITY_NAMES: Record<number, string> = {
    1: "Auto",
    2: "720p",
};

const ShowMode = {
    LockIcon: 0,
    LockIconRight: 1,
    EyeIconRight: 2,
} as const;

const ChannelStyle = {
    Classic: 0,
    Muted: 1,
} as const;

const ChannelFilter = {
    All: 0,
    VoiceChannels: 1,
    VoiceChannelsWithUsers: 2,
} as const;

const settings = definePluginSettings({
    channelFilter: {
        description: "Which hidden channels to show. Other hidden channels only show their name and topic if Discord didn't hide them, but in voice channels you can still see who's connected.",
        type: OptionType.SELECT,
        options: [
            { label: "All hidden channels", value: ChannelFilter.All, default: true },
            { label: "Only voice and stage channels", value: ChannelFilter.VoiceChannels },
            { label: "Only voice and stage channels with users connected", value: ChannelFilter.VoiceChannelsWithUsers },
        ],
        restartNeeded: true,
    },
    channelStyle: {
        description: "The style used to display hidden channels.",
        type: OptionType.SELECT,
        options: [
            { label: "Classic", value: ChannelStyle.Classic, default: true },
            { label: "Muted", value: ChannelStyle.Muted },
        ],
        restartNeeded: true,
    },
    showMode: {
        description: "The mode used to display hidden channels.",
        type: OptionType.SELECT,
        options: [
            { label: "Lock Icon replacing channel icon", value: ShowMode.LockIcon, default: true },
            { label: "Eye icon on the right", value: ShowMode.EyeIconRight },
            { label: "Lock icon on the right", value: ShowMode.LockIconRight },
        ],
        restartNeeded: true,
    },
});

const hiddenChannelIds = new Map<string, string>(); // channelId -> guildId
const selfRolesByGuild = new Map<string, Set<string>>();
let cachedSelfId = "";
let removeContextMenu: (() => void) | null = null;

function toBigInt(val: unknown): bigint {
    if (typeof val === "bigint") return val;
    if (typeof val === "number" && Number.isFinite(val)) return BigInt(Math.trunc(val));
    if (typeof val === "string" && /^\d+$/.test(val)) return BigInt(val);
    return 0n;
}

function getSelfId(override?: string): string {
    if (override) return override;
    if (cachedSelfId) return cachedSelfId;
    const id = stores.me()?.id;
    return typeof id === "string" ? id : "";
}

function recordGuildSelfRoles(g: Record<string, any>, selfId?: string, mergedMembers?: any[]): void {
    const gId = typeof g?.id === "string" ? g.id : "";
    const myId = getSelfId(selfId);
    if (!gId || !myId) return;
    let member: any;
    if (Array.isArray(mergedMembers)) {
        member = mergedMembers.find(m => String(m?.user_id ?? m?.user?.id ?? "") === myId);
        if (!member && mergedMembers.length === 1 && Array.isArray(mergedMembers[0]?.roles) && !mergedMembers[0]?.user_id && !mergedMembers[0]?.user?.id) {
            member = mergedMembers[0];
        }
    }
    if (!member && Array.isArray(g.members)) {
        member = g.members.find((m: any) => String(m?.user?.id ?? m?.user_id ?? "") === myId);
    }
    if (member && Array.isArray(member.roles)) {
        selfRolesByGuild.set(gId, new Set(member.roles.map(String)));
    }
}

function canViewChannel(
    ch: Record<string, any>,
    guild?: Record<string, any>,
    selfId?: string,
): boolean {
    const myId = getSelfId(selfId);
    const gId = String(guild?.id ?? ch.guild_id ?? "");
    const gObj = guild ?? (gId ? stores.guild(gId) : undefined);

    if (myId && gObj && String(gObj.owner_id ?? "") === myId) return true;

    let memberRoleIds = gId ? selfRolesByGuild.get(gId) : undefined;
    if (!memberRoleIds && myId && gObj) {
        const members: any[] = Array.isArray(gObj.members)
            ? gObj.members
            : Array.isArray(stores.guild(gId)?.members)
                ? stores.guild(gId)!.members
                : [];
        const selfMember = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === myId);
        if (selfMember && Array.isArray(selfMember.roles)) {
            memberRoleIds = new Set(selfMember.roles.map(String));
            if (gId) selfRolesByGuild.set(gId, memberRoleIds);
        }
    }
    const rolesSet = memberRoleIds ?? new Set<string>();

    const guildRoles: any[] = Array.isArray(gObj?.roles)
        ? gObj.roles
        : (gId && Array.isArray(stores.guild(gId)?.roles) ? stores.guild(gId)!.roles : []);
    const everyoneRole = gId ? guildRoles.find(r => String(r?.id ?? "") === gId) : undefined;
    let perms = everyoneRole ? toBigInt(everyoneRole.permissions) : 0n;
    for (const r of guildRoles) {
        if (r?.id && rolesSet.has(String(r.id))) {
            perms |= toBigInt(r.permissions);
        }
    }
    if ((perms & ADMINISTRATOR) !== 0n) return true;

    const overwrites: any[] = Array.isArray(ch.permission_overwrites) ? ch.permission_overwrites : [];
    // 1. @everyone overwrite
    if (gId) {
        const everyoneOw = overwrites.find(ow => ow && String(ow.id ?? "") === gId);
        if (everyoneOw) {
            perms &= ~toBigInt(everyoneOw.deny);
            perms |= toBigInt(everyoneOw.allow);
        }
    }

    // 2. Member role overwrites (combined)
    let roleDeny = 0n;
    let roleAllow = 0n;
    for (const ow of overwrites) {
        if (!ow) continue;
        const owId = String(ow.id ?? "");
        if (owId && owId !== gId && (ow.type === 0 || ow.type === "role" || ow.type === undefined) && rolesSet.has(owId)) {
            roleDeny |= toBigInt(ow.deny);
            roleAllow |= toBigInt(ow.allow);
        }
    }
    perms &= ~roleDeny;
    perms |= roleAllow;

    // 3. Member/user-specific overwrite
    if (myId) {
        const userOw = overwrites.find(
            ow => ow && String(ow.id ?? "") === myId && (ow.type === 1 || ow.type === "member" || ow.type === undefined),
        );
        if (userOw) {
            perms &= ~toBigInt(userOw.deny);
            perms |= toBigInt(userOw.allow);
        }
    }

    return (perms & VIEW_CHANNEL) !== 0n;
}

function isVoiceChannel(type: unknown): boolean {
    return type === 2 || type === 13;
}

function isForumLikeChannel(type: unknown): boolean {
    return type === 15 || type === 16;
}

function isPrivateChannel(type: unknown): boolean {
    return type === 1 || type === 3;
}

function formatDurationMinutes(minutes: number): string {
    if (minutes >= 1440 && minutes % 1440 === 0) {
        const d = minutes / 1440;
        return `${d} ${d === 1 ? "day" : "days"}`;
    }
    if (minutes >= 60 && minutes % 60 === 0) {
        const h = minutes / 60;
        return `${h} ${h === 1 ? "hour" : "hours"}`;
    }
    return `${minutes} ${minutes === 1 ? "minute" : "minutes"}`;
}

function formatSlowmode(seconds: number | undefined): string {
    if (!seconds) return "Off";
    if (seconds >= 3600 && seconds % 3600 === 0) {
        const h = seconds / 3600;
        return `${h} ${h === 1 ? "hour" : "hours"}`;
    }
    if (seconds >= 60 && seconds % 60 === 0) {
        const m = seconds / 60;
        return `${m} ${m === 1 ? "minute" : "minutes"}`;
    }
    return `${seconds} ${seconds === 1 ? "second" : "seconds"}`;
}

function formatHiddenChannelDetails(ch: Record<string, any>): string {
    const typeNum = Number(ch.type ?? 0);
    const typeName = CHANNEL_TYPE_NAMES[typeNum] ?? "Unknown";
    const flags = Number(ch.flags ?? 0);
    const isObfuscated = (flags & CHANNEL_FLAG_OBFUSCATED) !== 0;

    let categoryName = "None";
    if (ch.parent_id) {
        const parent = stores.channel(String(ch.parent_id));
        if (!parent || ((Number(parent.flags ?? 0) & CHANNEL_FLAG_OBFUSCATED) !== 0)) {
            categoryName = "Hidden Category Name";
        } else {
            categoryName = String(parent.name ?? parent.id);
        }
    }

    const lines: string[] = [
        `Type: ${typeName}`,
        `Category: ${categoryName}`,
        `Created: ${snowflakeDate(String(ch.id ?? ""))}`,
    ];

    if (!isObfuscated) {
        if (ch.topic) lines.push(`Topic: ${String(ch.topic)}`);

        const tags: string[] = [];
        if (ch.nsfw) tags.push("Age-restricted");
        if ((flags & CHANNEL_FLAG_IS_SPOILER_CHANNEL) !== 0) tags.push("Spoiler");
        if ((flags & CHANNEL_FLAG_REQUIRE_TAG) !== 0) tags.push("Posts require a tag");
        if (tags.length) lines.push(`Tags: ${tags.join(", ")}`);

        if (typeNum !== 5) {
            const slowmodeLabel = isForumLikeChannel(typeNum) ? "Post slowmode" : "Slowmode";
            lines.push(`${slowmodeLabel}: ${formatSlowmode(ch.rate_limit_per_user)}`);
        }
        if (isForumLikeChannel(typeNum)) {
            lines.push(`Slowmode in posts: ${formatSlowmode(ch.default_thread_rate_limit_per_user)}`);
        }
        if (typeNum === 0 || typeNum === 5 || isForumLikeChannel(typeNum)) {
            const threadWord = isForumLikeChannel(typeNum) ? "posts" : "threads";
            const archiveMin = Number(ch.default_auto_archive_duration ?? 4320);
            lines.push(`Hides inactive ${threadWord} after: ${formatDurationMinutes(archiveMin)}`);
        }
        if (typeNum === 15) {
            lines.push(`Default layout: ${FORUM_LAYOUT_NAMES[Number(ch.default_forum_layout ?? 0)] ?? "Not set"}`);
        }
        if (isForumLikeChannel(typeNum)) {
            lines.push(`Default sort order: ${FORUM_SORT_ORDER_NAMES[Number(ch.default_sort_order ?? 0)] ?? "Latest activity"}`);
        }
        if (isVoiceChannel(typeNum)) {
            const rawBitrate = Number(ch.bitrate ?? 64000);
            const bitrate = typeNum === 13 ? Math.min(rawBitrate, 64000) : rawBitrate;
            lines.push(`Bitrate: ${Math.round(bitrate / 1000)} kbps`);
            const limit = Number(ch.user_limit ?? 0);
            lines.push(`User limit: ${limit > 0 ? `${limit} users` : "Unlimited"}`);
            const vq = Number(ch.video_quality_mode ?? 1);
            lines.push(`Video quality: ${VIDEO_QUALITY_NAMES[vq] ?? "Auto"}`);
            if (typeNum === 2 && ch.rtc_region !== undefined) {
                lines.push(`Region: ${ch.rtc_region ?? "Automatic"}`);
            }
        }
    }

    if (isVoiceChannel(typeNum)) {
        const users = stores.voiceChannelUsers(String(ch.id ?? ""));
        if (users.length === 0) {
            lines.push("Connected: Nobody is connected right now.");
        } else {
            const names = users.map(u => {
                const uid = String(u?.user_id ?? u?.id ?? "");
                const cached = stores.user(uid);
                return cached?.global_name || cached?.username || uid;
            });
            lines.push(`Connected (${users.length}): ${names.join(", ")}`);
        }
    }

    return lines.join("\n");
}

function revealChannel(
    ch: Record<string, any>,
    guildId?: string,
    occupiedChannels?: Set<string>,
    guild?: Record<string, any>,
    selfId?: string,
): boolean {
    if (!ch || isPrivateChannel(ch.type) || !Array.isArray(ch.permission_overwrites)) return false;
    const isVoice = isVoiceChannel(ch.type);
    const filter = Number(settings.store.channelFilter) || ChannelFilter.All;
    if (filter === ChannelFilter.VoiceChannels && !isVoice) return false;
    if (filter === ChannelFilter.VoiceChannelsWithUsers) {
        if (!isVoice) return false;
        const chId = String(ch.id ?? "");
        const hasUsers = occupiedChannels
            ? occupiedChannels.has(chId)
            : stores.voiceChannelUsers(chId).length > 0;
        if (!hasUsers) return false;
    }

    const id = String(ch.id ?? "");
    const gId = String(guildId ?? guild?.id ?? ch.guild_id ?? "");
    const gObj = guild ?? (gId ? stores.guild(gId) : undefined);

    const hasViewDeny = ch.permission_overwrites.some((ow: any) => ow && (toBigInt(ow.deny) & VIEW_CHANNEL) !== 0n);
    const guildRoles: any[] = Array.isArray(gObj?.roles) ? gObj.roles : [];
    const everyoneRole = gId ? guildRoles.find(r => String(r?.id ?? "") === gId) : undefined;
    const baseLacksView = everyoneRole ? (toBigInt(everyoneRole.permissions) & VIEW_CHANNEL) === 0n : false;

    if (!hasViewDeny && !baseLacksView) {
        if (id) hiddenChannelIds.delete(id);
        return false;
    }

    if (canViewChannel(ch, gObj, selfId)) {
        if (id) hiddenChannelIds.delete(id);
        return false;
    }

    let clearedDeny = false;
    for (const ow of ch.permission_overwrites) {
        if (!ow) continue;
        const deny = toBigInt(ow.deny);
        if ((deny & VIEW_CHANNEL) !== 0n) {
            ow.deny = (deny & ~VIEW_CHANNEL).toString();
            clearedDeny = true;
        }
    }
    if (!clearedDeny && baseLacksView && gId) {
        const everyoneOw = ch.permission_overwrites.find((ow: any) => ow && String(ow.id ?? "") === gId);
        if (everyoneOw) {
            everyoneOw.allow = (toBigInt(everyoneOw.allow) | VIEW_CHANNEL).toString();
        } else {
            ch.permission_overwrites.push({
                id: gId,
                type: 0,
                allow: VIEW_CHANNEL.toString(),
                deny: "0",
            });
        }
    }

    if (id && gId) hiddenChannelIds.set(id, gId);
    if (typeof ch.name === "string" && !ch.name.includes("🔒") && !ch.name.includes("👁")) {
        const mode = Number(settings.store.showMode) || ShowMode.LockIcon;
        ch.name = mode === ShowMode.LockIcon
            ? `🔒-${ch.name}`
            : mode === ShowMode.EyeIconRight
                ? `${ch.name}-👁`
                : `${ch.name}-🔒`;
    }
    return true;
}

function patchGuild(g: Record<string, any>, selfId?: string, mergedMembers?: any[]): boolean {
    recordGuildSelfRoles(g, selfId, mergedMembers);
    if (!Array.isArray(g?.channels)) return false;
    const occupied = new Set<string>();
    if (Array.isArray(g.voice_states)) {
        for (const vs of g.voice_states) {
            if (typeof vs?.channel_id === "string") occupied.add(vs.channel_id);
        }
    }
    let changed = false;
    for (const ch of g.channels) {
        if (revealChannel(ch, g.id, occupied, g, selfId)) changed = true;
    }
    return changed;
}

function snowflakeDate(id: string): string {
    try {
        const ms = timestampFromSnowflake(id);
        return new Date(ms).toLocaleDateString();
    } catch {
        return "Unknown";
    }
}

definePlugin({
    name: "ShowHiddenChannels",
    description: "Shows hidden channels. Discord heavily limited this functionality. More info in the plugin settings.",
    authors: [
        { name: "BigDuck", id: "1024588272623681609" },
        { name: "Average React Enjoyer", id: "1004904120056029256" },
        { name: "D3SOX", id: "201052085641281538" },
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "rini", id: "0" },
        { name: "Oggetto", id: "619203349954166804" },
    ],
    tags: ["Servers", "Utility"],
    settings,

    start() {
        removeContextMenu = ui.contextMenus.add("channel-context", {
            id: "vc-shc-details",
            label: "Hidden Channel Info",
            icon: "icons/Lock.svg",
            onClick(event) {
                const chId = event.channelId;
                if (!chId) {
                    native.showToast?.("ShowHiddenChannels: no channel selected.", "warning");
                    return;
                }
                const ch = stores.channel(chId);
                if (!ch) {
                    native.showToast?.("ShowHiddenChannels: channel is not in cache.", "warning");
                    return;
                }
                const title = hiddenChannelIds.has(chId)
                    ? `Hidden Channel — ${ch.name || ch.id}`
                    : `Channel Details — ${ch.name || ch.id}`;
                ui.modals.alert(title, formatHiddenChannelDetails(ch));
            },
        });
    },

    stop() {
        removeContextMenu?.();
        removeContextMenu = null;
        hiddenChannelIds.clear();
        selfRolesByGuild.clear();
        cachedSelfId = "";
    },

    onBeforeRestRequest(request) {
        if (request.method !== "GET") return;
        const match = request.url.match(/\/channels\/(\d+)\/messages\b/);
        if (match && hiddenChannelIds.has(match[1])) {
            return { cancel: true };
        }
    },

    gateway: {
        CHANNEL_DELETE(ch: Record<string, any>) {
            if (ch?.id) hiddenChannelIds.delete(String(ch.id));
        },
        GUILD_DELETE(g: Record<string, any>) {
            const guildId = String(g?.id ?? "");
            if (!guildId) return;
            selfRolesByGuild.delete(guildId);
            for (const [chId, gId] of hiddenChannelIds) {
                if (gId === guildId) hiddenChannelIds.delete(chId);
            }
        },
        GUILD_MEMBER_UPDATE(m: Record<string, any>) {
            const gId = typeof m?.guild_id === "string" ? m.guild_id : "";
            const uid = String(m?.user?.id ?? m?.user_id ?? "");
            const myId = getSelfId();
            if (gId && myId && uid === myId && Array.isArray(m?.roles)) {
                selfRolesByGuild.set(gId, new Set(m.roles.map(String)));
            }
        },
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") cachedSelfId = data.user.id;
            if (!Array.isArray(data?.guilds)) return;
            const mergedMembers = Array.isArray(data.merged_members) ? data.merged_members : [];
            let changed = false;
            for (let i = 0; i < data.guilds.length; i++) {
                const g = data.guilds[i];
                const mm = Array.isArray(mergedMembers[i]) ? mergedMembers[i] : undefined;
                if (patchGuild(g, cachedSelfId || undefined, mm)) changed = true;
            }
            if (changed) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (patchGuild(g, cachedSelfId || undefined)) return g;
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            if (revealChannel(ch, undefined, undefined, undefined, cachedSelfId || undefined)) return ch;
        },
        CHANNEL_UPDATE(ch: Record<string, any>) {
            if (revealChannel(ch, undefined, undefined, undefined, cachedSelfId || undefined)) return ch;
        },
    },

    commands: [
        {
            name: "hiddenchannels",
            description: "List revealed hidden channels and their details in the current server",
            usage: "/hiddenchannels [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id;
                if (!guildId) {
                    messages.sendBotMessage(ctx.channelId, "Run this inside a server or pass a guild ID.");
                    return { cancel: true };
                }
                const channels = stores.channels(guildId).filter(ch => hiddenChannelIds.has(String(ch?.id ?? "")));
                if (!channels.length) {
                    messages.sendBotMessage(ctx.channelId, "No revealed hidden channels cached in this server.");
                    return { cancel: true };
                }
                const lines = channels.slice(0, 25).map(ch => {
                    const typeName = CHANNEL_TYPE_NAMES[Number(ch.type ?? 0)] ?? "Channel";
                    const extra: string[] = [typeName, `created ${snowflakeDate(String(ch.id))}`];
                    if (isVoiceChannel(ch.type)) {
                        const connectedUsers = stores.voiceChannelUsers(String(ch.id));
                        if (connectedUsers.length > 0) {
                            const names = connectedUsers.slice(0, 5).map(u => {
                                const uid = String(u?.user_id ?? u?.id ?? "");
                                const cached = stores.user(uid);
                                return cached?.global_name || cached?.username || uid;
                            });
                            extra.push(`${connectedUsers.length} connected: ${names.join(", ")}`);
                        }
                    }
                    if (ch.topic) extra.push(`topic: ${String(ch.topic).slice(0, 60)}`);
                    return `• ${ch.name || ch.id} (${extra.join(", ")})`;
                });
                messages.sendBotMessage(ctx.channelId, `Hidden channels (${channels.length}):\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
