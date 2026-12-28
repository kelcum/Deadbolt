import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore, RelationshipStore, UserStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const PAGE = 50;
const MAX_PRIORITIES = 250;
const CATEGORY = 4;
const FILTERS = [
    { label: "All unread", value: "unread" },
    { label: "Unread DMs", value: "dms" },
    { label: "Priority", value: "priority" },
    { label: "Reply needed", value: "waiting" },
];

interface Row {
    id: string;
    guildId?: string;
    label: string;
    group: string;
    unread: boolean;
    waiting: boolean;
    priority: boolean;
}

const settings = definePluginSettings({
    priorities: {
        type: OptionType.CUSTOM,
        description: "Priority channels",
        hidden: true,
        default: [] as { owner: string; channel: string; }[],
    },
});

const isPriority = (id: string) => settings.store.priorities.some(({ owner, channel }) => channel === id && owner === UserStore.getCurrentUser()?.id);

function togglePriority(id: string) {
    const owner = UserStore.getCurrentUser()!.id;
    const { priorities } = settings.store;
    if (isPriority(id)) settings.store.priorities = priorities.filter(p => p.owner !== owner || p.channel !== id);
    else if (priorities.length < MAX_PRIORITIES) settings.store.priorities = [...priorities, { owner, channel: id }];
}

const dmName = (channel: Record<string, any>) => (channel.recipients ?? channel.recipient_ids?.map(UserStore.getUser) ?? [])
    .map((user?: Record<string, any>) => user?.global_name ?? user?.username).filter(Boolean).join(", ");

function getRows(): Row[] {
    const me = UserStore.getCurrentUser()?.id;
    const unread = new Set(equicord.stores.unreadChannels().map(({ channel_id }) => channel_id));
    const blocked = new Set(RelationshipStore.getBlocked().map(({ id }) => id));
    const waiting = new Set(equicord.stores.cachedDmSummaries().filter(dm => !dm.group && !dm.isBot && dm.authorId !== me && !blocked.has(dm.authorId)).map(dm => dm.channel_id));
    const priorities = settings.store.priorities.filter(({ owner }) => owner === me).map(({ channel }) => channel);
    return [...new Set([...unread, ...waiting, ...priorities])].flatMap(id => {
        const channel = ChannelStore.getChannel(id);
        if (channel?.is_message_request || channel?.is_spam) waiting.delete(id);
        return channel && (unread.has(id) || waiting.has(id) || priorities.includes(id)) && (!channel.guild_id || PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)) ? [{
            id,
            guildId: channel.guild_id,
            label: channel.name || dmName(channel) || "Direct message",
            group: channel.guild_id ? GuildStore.getGuild(channel.guild_id)?.name ?? "Server" : "Direct messages",
            unread: unread.has(id),
            waiting: waiting.has(id),
            priority: priorities.includes(id),
        }] : [];
    }).sort((a, b) => Number(b.priority) - Number(a.priority) || a.group.localeCompare(b.group) || a.label.localeCompare(b.label));
}

function openInbox() {
    const me = UserStore.getCurrentUser()?.id;
    let limit = PAGE;
    let rows = getRows();
    let filter = "unread";
    let query = "";
    const body = (): Equicord.UiNode => {
        if (UserStore.getCurrentUser()?.id !== me) return { type: "text", text: "Account changed. Reopen the inbox." };
        const found = rows.filter(row => (filter === "dms" ? row.unread && !row.guildId : row[filter as "unread" | "priority" | "waiting"])
            && `${row.group} ${row.label}`.toLowerCase().includes(query.toLowerCase()));
        return {
            type: "stack",
            gap: 12,
            children: [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "input", id: "inbox-query", value: query, placeholder: "Search channels or servers", action: "query" },
                        { type: "select", id: "inbox-filter", value: filter, options: FILTERS, action: "filter" },
                    ],
                },
                { type: "text", text: `${found.length} conversation${found.length === 1 ? "" : "s"}`, size: 12, color: "muted" },
                {
                    type: "scroll",
                    maxHeight: 380,
                    gap: 8,
                    children: found.slice(0, limit).map(row => ({
                        type: "row",
                        gap: 8,
                        align: "center",
                        children: [
                            {
                                type: "stack",
                                gap: 2,
                                flexGrow: 1,
                                children: [
                                    { type: "text", text: row.label, weight: 600 },
                                    { type: "text", text: [row.group, row.priority && "Priority", row.waiting && "Reply needed"].filter(Boolean).join(" · "), size: 12, color: "muted" },
                                ],
                            },
                            { type: "button", id: `inbox-priority-${row.id}`, label: row.priority ? "Unpin" : "Priority", action: `priority:${row.id}` },
                            { type: "button", id: `inbox-open-${row.id}`, label: "Open", action: `open:${row.id}` },
                        ],
                    })),
                },
                ...(found.length > limit ? [{ type: "button" as const, id: "inbox-more", label: "Show more", action: "more" }] : []),
                ...(found.length ? [] : [{ type: "text" as const, text: "No matching conversations.", color: "muted" }]),
            ],
        };
    };
    const modal = openModal({
        title: "Smart inbox",
        size: "md",
        body: body(),
        footer: [
            { label: "Refresh", action: "refresh", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action, value) {
            const [kind, id] = action.split(":");
            if (kind !== "close" && UserStore.getCurrentUser()?.id !== me) return void modal.update({ body: body() });
            if (kind === "close" || kind === "open") {
                modal.close();
                if (kind === "open") openChannel?.(id, rows.find(row => row.id === id)?.guildId);
                return;
            }
            if (kind === "more") limit += PAGE;
            else if (kind === "query") {
                query = value ?? "";
                limit = PAGE;
            } else if (kind === "filter") {
                filter = value ?? "unread";
                limit = PAGE;
            } else {
                limit = PAGE;
                if (kind === "priority") togglePriority(id);
                rows = getRows();
            }
            modal.update({ body: body() });
        },
    });
}

const priorityMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = channelId && ChannelStore.getChannel(channelId);
    if (!channel || channel.type === CATEGORY) return;
    children.push({
        id: "db-inbox-priority",
        label: isPriority(channelId) ? "Remove inbox priority" : "Prioritize in inbox",
        onClick: () => togglePriority(channelId),
    });
};

definePlugin({
    name: "UnreadInbox",
    description: "Smart inbox for unread channels, priority conversations and DMs whose last message is from someone else.",
    authors: [DeadboltDevs.Zot],
    tags: ["Organisation", "Notifications"],
    settings,

    contextMenus: {
        "channel-context": priorityMenu,
        "thread-context": priorityMenu,
        "gdm-context": priorityMenu,
    },

    headerBarButton: {
        icon: "icons/ChatMarkUnread.svg",
        render: () => ({ icon: "icons/ChatMarkUnread.svg", label: "Smart inbox", tooltip: "Smart inbox", onClick: openInbox }),
    },
});
