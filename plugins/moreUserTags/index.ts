import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, storage } = equicord;

const TAG_DEFS = [
    { name: "WEBHOOK", displayName: "Webhook", description: "Messages sent by webhooks" },
    { name: "OWNER", displayName: "Owner", description: "Owns the server" },
    { name: "ADMINISTRATOR", displayName: "Admin", description: "Has the administrator permission" },
    { name: "MODERATOR_STAFF", displayName: "Staff", description: "Can manage the server, channels or roles" },
    { name: "MODERATOR", displayName: "Mod", description: "Can manage messages or kick/ban people" },
    { name: "VOICE_MODERATOR", displayName: "VC Mod", description: "Can manage voice chats" },
    { name: "CHAT_MODERATOR", displayName: "Chat Mod", description: "Can timeout people" },
] as const;

type TagName = typeof TAG_DEFS[number]["name"];

interface TagConfig {
    text: string;
    showInChat: boolean;
    showInNotChat: boolean;
}

type TagConfigMap = Record<TagName, TagConfig>;

const TAG_CONFIG_KEY = "MoreUserTags_tagSettings";

function getTagConfigs(): TagConfigMap {
    const saved = storage.get<Partial<Record<TagName, Partial<TagConfig>>>>(TAG_CONFIG_KEY, {}) ?? {};
    const out = {} as TagConfigMap;
    for (const def of TAG_DEFS) {
        const cur = saved[def.name];
        out[def.name] = {
            text: typeof cur?.text === "string" ? cur.text : def.displayName,
            showInChat: typeof cur?.showInChat === "boolean" ? cur.showInChat : true,
            showInNotChat: typeof cur?.showInNotChat === "boolean" ? cur.showInNotChat : true,
        };
    }
    return out;
}

function updateTagConfig(name: TagName, patch: Partial<TagConfig>): void {
    const current = getTagConfigs();
    current[name] = { ...current[name], ...patch };
    storage.set(TAG_CONFIG_KEY, current as unknown as Equicord.Json);
}

const settings = definePluginSettings({
    dontShowForBots: {
        description: "Don't show extra tags for bots (excluding webhooks)",
        type: OptionType.BOOLEAN,
        default: false,
    },
    dontShowBotTag: {
        description: "Only show extra tags for bots / Hide [APP] text",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    showWebhookTagFully: {
        description: "Show Webhook tag in followed channels like announcements",
        type: OptionType.BOOLEAN,
        default: false,
    },
    noAppsAllowed: {
        description: "Replaces app for bot",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    tagSettings: {
        type: OptionType.COMPONENT,
        description: "Configure tag labels and visibility",
        render(): Equicord.UiNode {
            const configs = getTagConfigs();
            return {
                type: "stack",
                gap: 10,
                children: [
                    ...TAG_DEFS.map(def => {
                        const cfg = configs[def.name];
                        return {
                            type: "card" as const,
                            gap: 6,
                            padding: 10,
                            bordered: true,
                            children: [
                                { type: "heading" as const, title: `${def.displayName} Tag`, description: def.description },
                                {
                                    type: "input" as const,
                                    id: `mut-text-${def.name}`,
                                    value: cfg.text,
                                    placeholder: `Text on tag (default: ${def.displayName})`,
                                    action: `text:${def.name}`,
                                },
                                {
                                    type: "switch" as const,
                                    id: `mut-chat-${def.name}`,
                                    label: "Show in messages",
                                    value: cfg.showInChat,
                                    action: `chat:${def.name}`,
                                },
                                {
                                    type: "switch" as const,
                                    id: `mut-notchat-${def.name}`,
                                    label: "Show in member list and profiles",
                                    value: cfg.showInNotChat,
                                    action: `notchat:${def.name}`,
                                },
                            ],
                        };
                    }),
                    {
                        type: "button" as const,
                        id: "mut-reset",
                        label: "Reset All Tags to Defaults",
                        icon: "icons/Trash.svg",
                        variant: "danger_secondary" as const,
                        action: "reset",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "reset") {
                storage.delete(TAG_CONFIG_KEY);
                native.showToast?.("MoreUserTags settings reset to defaults.", "info");
                return;
            }
            const [kind, tagName] = action.split(":") as [string, TagName];
            if (!TAG_DEFS.some(t => t.name === tagName)) return;
            const cfg = getTagConfigs()[tagName];
            if (kind === "text") {
                updateTagConfig(tagName, { text: value ?? "" });
            } else if (kind === "chat") {
                updateTagConfig(tagName, { showInChat: value !== undefined ? value === "true" : !cfg.showInChat });
            } else if (kind === "notchat") {
                updateTagConfig(tagName, { showInNotChat: value !== undefined ? value === "true" : !cfg.showInNotChat });
            }
        },
    },
});

const KICK_MEMBERS = 1n << 1n;
const BAN_MEMBERS = 1n << 2n;
const ADMINISTRATOR = 1n << 3n;
const MANAGE_CHANNELS = 1n << 4n;
const MANAGE_GUILD = 1n << 5n;
const MANAGE_MESSAGES = 1n << 13n;
const MUTE_MEMBERS = 1n << 22n;
const DEAFEN_MEMBERS = 1n << 23n;
const MOVE_MEMBERS = 1n << 24n;
const MANAGE_ROLES = 1n << 28n;
const MODERATE_MEMBERS = 1n << 40n;

function toBigInt(value: unknown): bigint {
    try {
        return BigInt(value as any ?? "0");
    } catch {
        return 0n;
    }
}

function computeChannelPermissions(guild: Record<string, any>, channel: Record<string, any> | undefined, userId: string): bigint {
    const guildId = String(guild.id ?? "");
    if (String(guild.owner_id ?? "") === userId) return ~0n;

    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
    const roleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
    const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];

    let perms = 0n;
    for (const r of roles) {
        const rid = String(r?.id ?? "");
        if (rid === guildId || roleIds.has(rid)) {
            perms |= toBigInt(r?.permissions);
        }
    }

    if ((perms & ADMINISTRATOR) === ADMINISTRATOR) return perms;

    const overwrites: any[] = Array.isArray(channel?.permission_overwrites) ? channel!.permission_overwrites : [];
    if (!overwrites.length) return perms;

    const everyoneOverwrite = overwrites.find(ow => String(ow?.id) === guildId);
    if (everyoneOverwrite) {
        perms &= ~toBigInt(everyoneOverwrite.deny);
        perms |= toBigInt(everyoneOverwrite.allow);
    }

    let roleAllow = 0n;
    let roleDeny = 0n;
    for (const ow of overwrites) {
        const oid = String(ow?.id ?? "");
        if (oid !== guildId && roleIds.has(oid)) {
            roleAllow |= toBigInt(ow.allow);
            roleDeny |= toBigInt(ow.deny);
        }
    }
    perms &= ~roleDeny;
    perms |= roleAllow;

    const memberOverwrite = overwrites.find(ow => String(ow?.id) === userId);
    if (memberOverwrite) {
        perms &= ~toBigInt(memberOverwrite.deny);
        perms |= toBigInt(memberOverwrite.allow);
    }

    return perms;
}

function isWebhookMessage(msg: Record<string, any> | undefined): boolean {
    if (!msg?.webhook_id) return false;
    const disc = msg.author?.discriminator;
    if (disc !== undefined && disc !== null && String(disc) !== "0000" && String(disc) !== "0") return false;
    const isFollowed = msg.type === 0 && Boolean(msg.message_reference) && !settings.store.showWebhookTagFully;
    return !isFollowed;
}

function getTagLabel(configs: TagConfigMap, name: TagName): string {
    const def = TAG_DEFS.find(t => t.name === name)!;
    return (configs[name]?.text || def.displayName).toUpperCase();
}

function computeTags(options: {
    guildId?: string;
    channelId?: string;
    userId: string;
    msg?: Record<string, any>;
    isChat?: boolean;
}): string[] {
    const { guildId, channelId, userId, msg, isChat = true } = options;
    const out: string[] = [];
    if (isChat && userId === "1") return out;

    const configs = getTagConfigs();
    const visible = (name: TagName) => (isChat ? configs[name].showInChat : configs[name].showInNotChat);
    const user = stores.user(userId) ?? msg?.author;

    if (isWebhookMessage(msg)) {
        if (visible("WEBHOOK")) out.push(getTagLabel(configs, "WEBHOOK"));
        return out;
    }

    if (user?.bot) {
        if (!settings.store.dontShowBotTag) out.push(settings.store.noAppsAllowed ? "BOT" : "APP");
        if (settings.store.dontShowForBots) return out;
    }

    if (!guildId) return out;
    const guild = stores.guild(guildId);
    if (!guild) return out;

    const isOwner = String(guild.owner_id ?? "") === userId;
    if (isOwner) {
        if (visible("OWNER")) out.push(getTagLabel(configs, "OWNER"));
        return out;
    }

    const channel = channelId ? stores.channel(channelId) : undefined;
    const perms = computeChannelPermissions(guild, channel, userId);

    if ((perms & ADMINISTRATOR) === ADMINISTRATOR && visible("ADMINISTRATOR")) {
        out.push(getTagLabel(configs, "ADMINISTRATOR"));
    } else if ((perms & (MANAGE_GUILD | MANAGE_CHANNELS | MANAGE_ROLES)) !== 0n && visible("MODERATOR_STAFF")) {
        out.push(getTagLabel(configs, "MODERATOR_STAFF"));
    } else if ((perms & (MANAGE_MESSAGES | KICK_MEMBERS | BAN_MEMBERS)) !== 0n && visible("MODERATOR")) {
        out.push(getTagLabel(configs, "MODERATOR"));
    } else if ((perms & (MOVE_MEMBERS | MUTE_MEMBERS | DEAFEN_MEMBERS)) !== 0n && visible("VOICE_MODERATOR")) {
        out.push(getTagLabel(configs, "VOICE_MODERATOR"));
    } else if ((perms & MODERATE_MEMBERS) === MODERATE_MEMBERS && visible("CHAT_MODERATOR")) {
        out.push(getTagLabel(configs, "CHAT_MODERATOR"));
    }

    return out;
}

const cleanups: (() => void)[] = [];

async function inspectUserTags(event: Equicord.UiClickEvent, isChat: boolean): Promise<void> {
    const msg = event.messageId ? await getContextMessage(event) : undefined;
    const userId = msg?.author?.id ? String(msg.author.id) : (event.userId ? String(event.userId) : "");
    const channelId = event.channelId ? String(event.channelId) : undefined;
    const guildId = event.guildId || (channelId ? stores.channel(channelId)?.guild_id : undefined);
    if (!userId) {
        native.showToast?.("MoreUserTags: no user available in context.", "warning");
        return;
    }
    const computed = computeTags({ guildId, channelId, userId, msg, isChat });
    const user = stores.user(userId) ?? msg?.author;
    const name = String(user?.global_name || user?.username || userId);
    const guildName = guildId ? (stores.guild(guildId)?.name || guildId) : "Direct Message";
    const summary = computed.length ? `[${computed.join("] [")}]` : "No special moderation/staff tags";
    ui.modals.alert("User Role Tags", `User: ${name} (${userId})\nServer: ${guildName}\nTags: ${summary}`);
}

definePlugin({
    name: "MoreUserTags",
    description: "Adds tags for webhooks and moderative roles (owner, admin, etc.)",
    tags: ["Appearance", "Chat"],
    authors: [
        { name: "Cynosphere", id: "150745989836308480" },
        { name: "sunnie", id: "406028027768733696" },
        { name: "RyanCaoDev", id: "952235800110694471" },
        { name: "LordElias", id: "319460781567639554" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Hen", id: "279266228151779329" },
        { name: "meowabyte", id: "105170831130234880" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.memberList.add("more-user-tags", {
                header: true,
                icon: "icons/Tag.svg",
                label: "Role Tags",
                tooltip: "Inspect moderation & staff role tags",
                color: "default",
                onClick(event) {
                    void inspectUserTags(event, false);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "usertags",
            description: "Inspect computed moderation/staff tags for a user in this server",
            usage: "/usertags [userId] [guildId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || (stores.me()?.id ? String(stores.me()!.id) : "");
                const guildId = ctx.args[1] || stores.channel(ctx.channelId)?.guild_id;
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /usertags <userId> [guildId]");
                    return { cancel: true };
                }
                const computed = computeTags({ guildId, channelId: ctx.channelId, userId, isChat: true });
                messages.sendBotMessage(
                    ctx.channelId,
                    computed.length ? `Tags for ${userId}: [${computed.join("] [")}]` : `No special tags for ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
