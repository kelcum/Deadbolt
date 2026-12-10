const { OptionType, definePlugin, definePluginSettings, RestAPI, messages, stores, ui, native } = equicord;

interface InviteCacheEntry {
    code: string;
    expiresAt: number | null;
    maxUses: number | null;
    uses: number | null;
}

type DropEntity =
    | { kind: "user"; id: string }
    | { kind: "channel"; id: string; guildId?: string }
    | { kind: "guild"; id: string };

type InviteResult =
    | { ok: true; url: string }
    | { ok: false; reason: "missing" | "failed" };

const inviteCache = new Map<string, InviteCacheEntry>();
const cleanups: (() => void)[] = [];

const USER_MENTION_RE = /<@!?(\d{17,20})>/;
const USER_PROFILE_URL_RE = /discord(?:(?:app)?\.com|:\/\/-?)\/users\/(\d{17,20})/;
const USER_AVATAR_RE = /cdn\.discordapp\.com\/(?:avatars|users)\/(\d{17,20})\//;
const GUILD_USER_AVATAR_RE = /cdn\.discordapp\.com\/guilds\/\d{17,20}\/users\/(\d{17,20})\/avatars\//;
const CHANNEL_MENTION_RE = /<#(\d{17,20})>/;
const CHANNEL_URL_RE = /discord(?:(?:app)?\.com|:\/\/-?)\/channels\/(?:(@me)|(\d{17,20}))\/(\d{17,20})/;
const GUILD_ICON_RE = /cdn\.discordapp\.com\/icons\/(\d{17,20})\//;

const settings = definePluginSettings({
    userOutput: {
        type: OptionType.SELECT,
        description: "User drop output.",
        options: [
            { label: "Mention user", value: "mention", default: true },
            { label: "User ID", value: "id" },
        ],
    },
    channelOutput: {
        type: OptionType.SELECT,
        description: "Channel drop output.",
        options: [
            { label: "#channel mention", value: "mention", default: true },
            { label: "Channel link", value: "link" },
        ],
    },
    inviteExpireAfter: {
        type: OptionType.SELECT,
        description: "Invite expiration.",
        options: [
            { label: "30 minutes", value: 1800 },
            { label: "1 hour", value: 3600 },
            { label: "6 hours", value: 21600 },
            { label: "12 hours", value: 43200 },
            { label: "1 day", value: 86400 },
            { label: "7 days", value: 604800 },
            { label: "Never", value: 0, default: true },
        ],
    },
    inviteMaxUses: {
        type: OptionType.SELECT,
        description: "Invite max uses.",
        options: [
            { label: "No limit", value: 0, default: true },
            { label: "1 use", value: 1 },
            { label: "5 uses", value: 5 },
            { label: "10 uses", value: 10 },
            { label: "25 uses", value: 25 },
            { label: "50 uses", value: 50 },
            { label: "100 uses", value: 100 },
        ],
    },
    inviteTemporaryMembership: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Grant temporary membership.",
    },
    reuseExistingInvites: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Reuse existing invite instead of creating a new one.",
    },
    allowChatBodyDrop: {
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
        description: "Allow dropping into the main chat body to insert text.",
    },
});

function isInviteExpired(invite: InviteCacheEntry): boolean {
    const now = Date.now();
    const expired = invite.expiresAt !== null && invite.expiresAt <= now;
    const exhausted = invite.maxUses !== null && invite.uses !== null && invite.uses >= invite.maxUses;
    return expired || exhausted;
}

function isInviteCapableChannel(ch: Record<string, any> | undefined): boolean {
    if (!ch || !ch.guild_id) return false;
    const type = Number(ch.type);
    // Exclude DM (1), Group DM (3), Category (4), and Thread types (10, 11, 12)
    return type !== 1 && type !== 3 && type !== 4 && type !== 10 && type !== 11 && type !== 12;
}

function resolveGuildInviteChannelId(guildId: string, preferredChannelId?: string): string | null {
    if (preferredChannelId) {
        const cur = stores.channel(preferredChannelId);
        if (cur && cur.guild_id === guildId && isInviteCapableChannel(cur)) return String(cur.id);
    }
    const guild = stores.guild(guildId);
    const preferredIds = [guild?.system_channel_id, guild?.rules_channel_id, guild?.public_updates_channel_id]
        .filter((id): id is string => typeof id === "string" && id.length > 0);
    for (const id of preferredIds) {
        const ch = stores.channel(id);
        if (isInviteCapableChannel(ch)) return id;
    }
    const candidates = stores.channels(guildId)
        .filter(isInviteCapableChannel)
        .sort((a, b) => {
            const pa = typeof a.position === "number" ? a.position : 0;
            const pb = typeof b.position === "number" ? b.position : 0;
            if (pa === pb) return String(a.id).localeCompare(String(b.id));
            return pa - pb;
        });
    return candidates[0]?.id ? String(candidates[0].id) : null;
}

function getDmRecipientId(ch: Record<string, any> | undefined): string | null {
    if (!ch || !Array.isArray(ch.recipients) || ch.recipients.length === 0) return null;
    const meId = stores.me()?.id;
    for (const r of ch.recipients) {
        const id = typeof r === "string" ? r : r?.id;
        if (typeof id === "string" && id && id !== meId) return id;
    }
    const first = ch.recipients[0];
    const fallback = typeof first === "string" ? first : first?.id;
    return typeof fallback === "string" && fallback ? fallback : null;
}

function formatUserOutput(userId: string): string {
    return settings.store.userOutput === "id" ? userId : `<@${userId}>`;
}

function formatChannelOutput(channelId: string, guildId?: string): string {
    const ch = stores.channel(channelId);
    const type = Number(ch?.type);
    if (type === 1) {
        const recipientId = getDmRecipientId(ch);
        if (recipientId) return formatUserOutput(recipientId);
        return `https://discord.com/channels/@me/${channelId}`;
    }
    if (type === 3) return `https://discord.com/channels/@me/${channelId}`;
    if (settings.store.channelOutput === "link") {
        const effectiveGuildId = guildId ?? ch?.guild_id ?? "@me";
        return `https://discord.com/channels/${effectiveGuildId}/${channelId}`;
    }
    return `<#${channelId}>`;
}

function parseEntityString(raw: string): DropEntity | null {
    const value = raw.trim();
    if (!value) return null;
    if (value.startsWith("{")) {
        try {
            const parsed = JSON.parse(value);
            const id = parsed?.id ?? parsed?.userId ?? parsed?.channelId ?? parsed?.guildId;
            const kind = String(parsed?.kind ?? parsed?.type ?? parsed?.itemType ?? "").toLowerCase();
            if (typeof id === "string" && id) {
                if (kind.includes("user")) return { kind: "user", id };
                if (kind.includes("channel")) return { kind: "channel", id, guildId: parsed?.guildId };
                if (kind.includes("guild") || kind.includes("server")) return { kind: "guild", id };
            }
        } catch {
            // Not JSON
        }
    }

    const userMatch =
        USER_MENTION_RE.exec(value) ??
        USER_PROFILE_URL_RE.exec(value) ??
        GUILD_USER_AVATAR_RE.exec(value) ??
        USER_AVATAR_RE.exec(value);
    if (userMatch?.[1]) return { kind: "user", id: userMatch[1] };

    const chanMention = CHANNEL_MENTION_RE.exec(value);
    if (chanMention?.[1]) return { kind: "channel", id: chanMention[1] };

    const chanUrl = CHANNEL_URL_RE.exec(value);
    if (chanUrl?.[3]) {
        const guildId = chanUrl[1] === "@me" ? "@me" : chanUrl[2];
        return { kind: "channel", id: chanUrl[3], guildId: guildId || undefined };
    }

    const guildIcon = GUILD_ICON_RE.exec(value);
    if (guildIcon?.[1]) return { kind: "guild", id: guildIcon[1] };

    const snowflake = value.match(/\d{17,20}/)?.[0];
    if (snowflake) {
        if (stores.channel(snowflake)) return { kind: "channel", id: snowflake };
        if (stores.guild(snowflake)) return { kind: "guild", id: snowflake };
        if (stores.user(snowflake)) return { kind: "user", id: snowflake };
    }
    return null;
}

async function fetchReusableInvite(cacheKey: string, channelId: string): Promise<InviteResult> {
    const cached = inviteCache.get(cacheKey);
    if (cached && cached.maxUses === null && !isInviteExpired(cached)) {
        return { ok: true, url: `https://discord.gg/${cached.code}` };
    }
    try {
        const res = await RestAPI.get<any[]>({ url: `/channels/${channelId}/invites` });
        if (!Array.isArray(res.body)) return { ok: false, reason: "failed" };
        const now = Date.now();
        const inv = res.body.find(item => {
            if (!item || typeof item.code !== "string") return false;
            const expiresAt = item.expires_at ? Date.parse(item.expires_at) : null;
            const maxUses = item.max_uses === 0 ? null : (item.max_uses ?? null);
            const uses = item.uses ?? null;
            const notExpired = expiresAt === null || expiresAt > now;
            const usesLeft = maxUses === null || uses === null || uses < maxUses;
            return notExpired && usesLeft;
        });
        if (!inv?.code) return { ok: false, reason: "missing" };
        inviteCache.set(cacheKey, {
            code: inv.code,
            expiresAt: inv.expires_at ? Date.parse(inv.expires_at) : null,
            maxUses: inv.max_uses === 0 ? null : (inv.max_uses ?? null),
            uses: inv.uses ?? null,
        });
        return { ok: true, url: `https://discord.gg/${inv.code}` };
    } catch {
        return { ok: false, reason: "failed" };
    }
}

async function createOrReuseInvite(channelId: string, cacheKey: string): Promise<InviteResult> {
    if (settings.store.reuseExistingInvites) {
        return await fetchReusableInvite(cacheKey, channelId);
    }
    try {
        const maxAge = Number(settings.store.inviteExpireAfter) || 0;
        const maxUses = Number(settings.store.inviteMaxUses) || 0;
        const res = await RestAPI.post<{ code?: string }>({
            url: `/channels/${channelId}/invites`,
            body: {
                max_age: maxAge,
                max_uses: maxUses,
                temporary: Boolean(settings.store.inviteTemporaryMembership),
                unique: true,
            },
        });
        const code = res?.body?.code;
        if (!code) return { ok: false, reason: "failed" };
        inviteCache.set(cacheKey, {
            code,
            expiresAt: maxAge > 0 ? Date.now() + maxAge * 1000 : null,
            maxUses: maxUses === 0 ? null : maxUses,
            uses: 0,
        });
        return { ok: true, url: `https://discord.gg/${code}` };
    } catch {
        return { ok: false, reason: "failed" };
    }
}

definePlugin({
    name: "Dragify",
    description: "Drop users, channels, or servers into chat to insert mentions or invites.",
    tags: ["Chat", "Servers", "Utility", "Voice"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    settings,

    start() {
        while (cleanups.length) cleanups.pop()?.();
        cleanups.push(
            ui.contextMenus.add("user-context", {
                id: "dragify-copy-user",
                label: "Dragify: Copy User",
                icon: "icons/Drag.svg",
                onClick(event) {
                    if (!event.userId) return;
                    const text = formatUserOutput(event.userId);
                    native.copyToClipboard?.(text);
                    native.showToast?.(`Copied ${text}`, "success");
                },
            }),
            ui.contextMenus.add("channel-context", {
                id: "dragify-copy-channel",
                label: "Dragify: Copy Channel",
                icon: "icons/Drag.svg",
                onClick(event) {
                    if (!event.channelId) return;
                    const ch = stores.channel(event.channelId);
                    const text = Number(ch?.type) === 3
                        ? `https://discord.com/channels/@me/${event.channelId}`
                        : formatChannelOutput(event.channelId, event.guildId);
                    native.copyToClipboard?.(text);
                    native.showToast?.(`Copied ${text}`, "success");
                },
            }),
            ui.contextMenus.add("guild-context", {
                id: "dragify-copy-invite",
                label: "Dragify: Copy Server Invite",
                icon: "icons/LinkPlus.svg",
                async onClick(event) {
                    const guildId = event.guildId;
                    if (!guildId) return;
                    const inviteChannelId = resolveGuildInviteChannelId(guildId, event.channelId);
                    if (!inviteChannelId) {
                        native.showToast?.("No channel available for invites.", "critical");
                        return;
                    }
                    const result = await createOrReuseInvite(inviteChannelId, guildId);
                    if (!result.ok) {
                        native.showToast?.(
                            settings.store.reuseExistingInvites
                                ? (result.reason === "missing" ? "No reusable invite available." : "Unable to reuse invite.")
                                : "Unable to create invite.",
                            "critical",
                        );
                        return;
                    }
                    native.copyToClipboard?.(result.url);
                    native.showToast?.(`Invite created: ${result.url}`, "success");
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        inviteCache.clear();
    },

    commands: [
        {
            name: "draginvite",
            description: "Create or reuse a channel/server invite using Dragify settings (usage: /draginvite [channelId|guildId])",
            usage: "/draginvite [channelId|guildId]",
            execute(ctx) {
                const rawArg = ctx.args[0] || "";
                const parsed = rawArg ? parseEntityString(rawArg) : null;
                const rawTarget = parsed?.id ?? (rawArg || ctx.channelId);
                const isGuild = parsed?.kind === "guild" || Boolean(stores.guild(rawTarget) && !stores.channel(rawTarget));
                const targetChannel = isGuild
                    ? resolveGuildInviteChannelId(rawTarget, ctx.channelId)
                    : rawTarget;
                if (!targetChannel) {
                    messages.sendBotMessage(ctx.channelId, "No channel available for invites.");
                    return { cancel: true };
                }
                const cacheKey = isGuild ? rawTarget : (stores.channel(targetChannel)?.guild_id ?? targetChannel);
                void createOrReuseInvite(targetChannel, cacheKey).then(result => {
                    if (result.ok) {
                        native.copyToClipboard?.(result.url);
                        messages.sendBotMessage(ctx.channelId, `Created invite: ${result.url}`);
                    } else {
                        messages.sendBotMessage(
                            ctx.channelId,
                            settings.store.reuseExistingInvites
                                ? (result.reason === "missing" ? "No reusable invite available." : "Unable to reuse invite.")
                                : "Unable to create invite.",
                        );
                    }
                });
                return { cancel: true };
            },
        },
        {
            name: "dragify",
            description: "Format a Discord user/channel/server URL, mention, or ID using Dragify output rules",
            usage: "/dragify <url|mention|id>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /dragify <user/channel/server URL, mention, or ID>");
                    return { cancel: true };
                }
                const entity = parseEntityString(raw);
                if (!entity) {
                    messages.sendBotMessage(ctx.channelId, `Could not resolve a Discord user, channel, or server from "${raw}".`);
                    return { cancel: true };
                }
                if (entity.kind === "user") {
                    const text = formatUserOutput(entity.id);
                    native.copyToClipboard?.(text);
                    messages.sendBotMessage(ctx.channelId, `Copied user output: ${text}`);
                    return { cancel: true };
                }
                if (entity.kind === "channel") {
                    const text = formatChannelOutput(entity.id, entity.guildId);
                    native.copyToClipboard?.(text);
                    messages.sendBotMessage(ctx.channelId, `Copied channel output: ${text}`);
                    return { cancel: true };
                }
                const inviteChannelId = resolveGuildInviteChannelId(entity.id, ctx.channelId);
                if (!inviteChannelId) {
                    messages.sendBotMessage(ctx.channelId, "No channel available for invites.");
                    return { cancel: true };
                }
                void createOrReuseInvite(inviteChannelId, entity.id).then(result => {
                    if (result.ok) {
                        native.copyToClipboard?.(result.url);
                        messages.sendBotMessage(ctx.channelId, `Copied server invite: ${result.url}`);
                    } else {
                        messages.sendBotMessage(
                            ctx.channelId,
                            settings.store.reuseExistingInvites
                                ? (result.reason === "missing" ? "No reusable invite available." : "Unable to reuse invite.")
                                : "Unable to create invite.",
                        );
                    }
                });
                return { cancel: true };
            },
        },
    ],
});
