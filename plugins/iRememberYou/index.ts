import { definePluginSettings } from "@api/Settings";
import * as Storage from "@api/Storage";
import { ChannelStore, GuildStore, MessageStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

interface RememberedUser {
    id: string;
    username: string;
    globalName?: string;
    guildId?: string;
    guildName?: string;
    isOwner?: boolean;
    lastSeen: number;
}

const STORAGE_KEY = "usersCollection";
const MAX_USERS = 1500;
const usersMap = new Map<string, RememberedUser>();
const guildNames = new Map<string, string>();
let dirty = false;
let saveTimer: number | null = null;
let filterQuery = "";

function loadStored(): void {
    usersMap.clear();
    const raw = Storage.get<unknown>(STORAGE_KEY, {});
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return;
    for (const [id, entry] of Object.entries(raw as Record<string, any>)) {
        if (entry && typeof entry.username === "string") {
            usersMap.set(id, {
                id,
                username: entry.username,
                globalName: typeof entry.globalName === "string" ? entry.globalName : undefined,
                guildId: typeof entry.guildId === "string" ? entry.guildId : undefined,
                guildName: typeof entry.guildName === "string" ? entry.guildName : undefined,
                isOwner: Boolean(entry.isOwner),
                lastSeen: typeof entry.lastSeen === "number" ? entry.lastSeen : 0,
            });
        }
    }
}

function flush(): void {
    if (!dirty) return;
    dirty = false;
    const obj: Record<string, RememberedUser> = {};
    for (const [id, entry] of usersMap) obj[id] = entry;
    Storage.set(STORAGE_KEY, obj as unknown as Equicord.Json);
}

function remember(user: any, guildId?: string, isOwner?: boolean): void {
    if (!user || typeof user.id !== "string" || !user.username) return;
    if (user.bot) return;
    if (usersMap.size >= MAX_USERS && !usersMap.has(user.id)) {
        const oldest = usersMap.keys().next().value;
        if (oldest !== undefined) usersMap.delete(oldest);
    }
    const prev = usersMap.get(user.id);
    const resolvedGuildName = (guildId ? (guildNames.get(guildId) ?? GuildStore.getGuild(guildId)?.name) : undefined) ?? prev?.guildName;
    usersMap.set(user.id, {
        id: user.id,
        username: user.username,
        globalName: typeof user.global_name === "string" ? user.global_name : prev?.globalName,
        guildId: guildId ?? prev?.guildId,
        guildName: resolvedGuildName,
        isOwner: Boolean(isOwner || prev?.isOwner),
        lastSeen: Date.now(),
    });
    dirty = true;
}

function hydrateFromStores(): void {
    const meId = UserStore.getCurrentUser()?.id;
    for (const g of GuildStore.getGuilds()) {
        if (typeof g?.id === "string" && typeof g?.name === "string") {
            guildNames.set(g.id, g.name);
        }
        if (typeof g?.owner_id === "string") {
            const owner = UserStore.getUser(g.owner_id);
            if (owner) remember(owner, g.id, true);
        }
        if (meId && g?.owner_id === meId && Array.isArray(g.members)) {
            for (const m of g.members.slice(0, 1000)) {
                if (m?.user) remember(m.user, g.id, m.user.id === g.owner_id);
            }
        }
    }
}

function filteredUsers(query: string): RememberedUser[] {
    const q = query.trim().toLowerCase();
    const list = Array.from(usersMap.values()).sort((a, b) => b.lastSeen - a.lastSeen);
    if (!q) return list;
    return list.filter(u =>
        u.username.toLowerCase().includes(q)
        || (u.globalName?.toLowerCase().includes(q) ?? false)
        || (u.guildName?.toLowerCase().includes(q) ?? false)
        || u.id.includes(q),
    );
}

function formatSeen(ts: number): string {
    if (!ts) return "";
    try {
        return new Date(ts).toISOString().slice(0, 10);
    } catch {
        return "";
    }
}

const settings = definePluginSettings({
    rememberedUsers: {
        type: OptionType.COMPONENT,
        description: "Browse, search, and export users saved by IRememberYou",
        render(): Equicord.UiNode {
            const list = filteredUsers(filterQuery);
            const groups = new Map<string, RememberedUser[]>();
            for (const user of list) {
                const key = user.guildId ?? "dm";
                const group = groups.get(key);
                if (group) group.push(user);
                else groups.set(key, [user]);
            }
            const rows: Equicord.UiNode[] = [];
            if (!list.length) rows.push({ type: "text", text: usersMap.size ? "No matching remembered users." : "It's empty right now", color: "muted" });
            for (const [key, users] of [...groups].sort((a, b) => b[1].length - a[1].length)) {
                const heading: Equicord.UiNode[] = [{ type: "text", text: users[0].guildName || "DM", weight: 600 }];
                if (key !== "dm") heading.push({
                    type: "button", id: `copy-guild-${key}`, label: "Copy Server ID", icon: "icons/Copy.svg",
                    variant: "secondary", size: "small", action: `copyGuild:${key}`,
                });
                rows.push({ type: "row", justify: "between", children: heading });
                for (const u of users) {
                    rows.push({
                        type: "row",
                        align: "center",
                        gap: 8,
                        children: [
                            { type: "avatar", userId: u.id, name: u.username, size: 24 },
                            { type: "user_mention", userId: u.id, name: u.globalName || u.username },
                            { type: "text", text: `${u.isOwner ? "owner* " : ""}${formatSeen(u.lastSeen)}`, color: "muted" },
                            {
                                type: "button", id: `copy-${u.id}`, label: "Copy User ID", icon: "icons/Copy.svg",
                                variant: "secondary", size: "small", action: `copy:${u.id}`,
                            },
                        ],
                    });
                }
            }

            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "heading",
                        title: `I Remember You (${usersMap.size} saved)`,
                        description: "Provides a list of users you have communicated with, mentioned, or who own servers you belong to.",
                    },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "input",
                                id: "filter-users",
                                value: filterQuery,
                                placeholder: "Filter by username, server, or ID",
                                action: "filter",
                            },
                            {
                                type: "button",
                                id: "clear-users",
                                label: "Clear",
                                icon: "icons/Trash.svg",
                                variant: "danger_secondary",
                                size: "small",
                                action: "clear",
                            },
                        ],
                    },
                    {
                        type: "card",
                        bordered: true,
                        gap: 4,
                        children: [{ type: "scroll", id: "remembered-users", maxHeight: 400, gap: 4, children: rows }],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "filter") {
                filterQuery = value ?? "";
            } else if (action.startsWith("copy:")) {
                const id = action.slice(5);
                copyToClipboard?.(id);
            } else if (action.startsWith("copyGuild:")) {
                const id = action.slice(10);
                copyToClipboard?.(id);
            } else if (action === "clear") {
                usersMap.clear();
                dirty = true;
                flush();
            }
        },
    },
});

definePlugin({
    name: "IRememberYou",
    description: "Locally saves everyone you've been communicating with (including servers), in case of lose",
    authors: [EquicordDevs.zoodogood, EquicordDevs.keircn, EquicordDevs.tt],
    tags: ["Chat", "Servers"],
    settings,

    start() {
        loadStored();
        hydrateFromStores();
        saveTimer = setInterval(flush, 30_000);
    },

    stop() {
        flush();
        if (saveTimer !== null) {
            clearInterval(saveTimer);
            saveTimer = null;
        }
        usersMap.clear();
        guildNames.clear();
        filterQuery = "";
    },

    onBeforeMessageSend(channelId, message) {
        if (!message.content) return;
        const guildId = ChannelStore.getChannel(channelId)?.guild_id;
        for (const m of message.content.matchAll(/<@!?(\d{17,23})>/g)) {
            const u = UserStore.getUser(m[1]);
            if (u) remember(u, guildId);
        }
    },

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !/^\/channels\/(\d+)\/messages(?:\?|$)/.test(req.url)) return;
        const ref = req.body?.message_reference;
        if (ref?.channel_id && ref?.message_id) {
            const replied = MessageStore.getMessage(String(ref.channel_id), String(ref.message_id));
            if (replied?.author) {
                const guildId = ChannelStore.getChannel(String(ref.channel_id))?.guild_id;
                remember(replied.author, guildId);
            }
        }
    },

    gateway: {
        READY(data: Record<string, any>) {
            const readyUsers = new Map<string, any>();
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (typeof u?.id === "string") readyUsers.set(u.id, u);
                    remember(u);
                }
            }
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (Array.isArray(ch?.recipients)) {
                        for (const u of ch.recipients) remember(u);
                    }
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (typeof g?.id === "string" && typeof g?.name === "string") guildNames.set(g.id, g.name);
                    if (typeof g?.owner_id === "string") {
                        const owner = readyUsers.get(g.owner_id) ?? UserStore.getUser(g.owner_id);
                        if (owner) remember(owner, g.id, true);
                    }
                    if (Array.isArray(g?.members)) {
                        for (const m of g.members) remember(m?.user, g.id, m?.user?.id === g.owner_id);
                    }
                }
            }
            flush();
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (typeof g?.id === "string" && typeof g?.name === "string") guildNames.set(g.id, g.name);
            if (typeof g?.owner_id === "string") {
                const owner = UserStore.getUser(g.owner_id);
                if (owner) remember(owner, g.id, true);
            }
            if (Array.isArray(g?.members)) {
                for (const m of g.members) remember(m?.user, g.id, m?.user?.id === g.owner_id);
            }
        },
        MESSAGE_CREATE(msg: { author?: any; guild_id?: string; referenced_message?: { author?: any; }; mentions?: any[]; }) {
            if (msg?.author) remember(msg.author, msg.guild_id);
            if (msg?.referenced_message?.author) remember(msg.referenced_message.author, msg.guild_id);
            if (Array.isArray(msg?.mentions)) {
                for (const u of msg.mentions) remember(u, msg.guild_id);
            }
        },
    },
});
