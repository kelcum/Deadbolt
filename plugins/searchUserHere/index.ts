import { RestAPI } from "@api/RestAPI";
import { ChannelStore, GuildStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin from "@utils/types";

const PAGE_SIZE = 25;
let popup: Equicord.CustomModalHandle | undefined;
const NOT_SEARCHABLE = [4, 14, 15, 16];

interface Scope {
    id: string;
    label: string;
    guildId?: string;
    channelId?: string;
}

interface SearchMessage {
    id: string;
    channel_id: string;
    content: string;
    timestamp: string;
    author: { id: string; };
    attachments: { filename: string; }[];
    mentions: { id: string; username: string; global_name?: string | null; }[];
    embeds: unknown[];
}

const nameOf = (userId: string) => {
    const user = UserStore.getUser(userId);
    return user?.global_name || user?.username;
};

function scopesFor(userId: string, channelId: string | null | undefined, guildId: string | undefined): Scope[] {
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    const here = channel && !NOT_SEARCHABLE.includes(channel.type) ? channel : undefined;
    if (here && !here.guild_id) return [{ id: "chat", label: "In this chat", channelId: here.id }];
    const scopes: Scope[] = [];
    if (here) scopes.push({ id: "channel", label: `In #${here.name}`, guildId: here.guild_id, channelId: here.id });
    const guild = GuildStore.getGuild(here?.guild_id ?? guildId ?? "");
    if (guild) scopes.push({ id: "server", label: `In ${guild.name}`, guildId: guild.id });
    if (scopes.length) return scopes;
    const dm = ChannelStore.getChannels().find(c => c.type === 1 && (c.recipients?.[0]?.id ?? c.recipient_ids?.[0]) === userId);
    return dm ? [{ id: "dm", label: "In your DMs", channelId: dm.id }] : [];
}

function readable({ content, mentions }: SearchMessage, guildId: string | undefined) {
    return content
        .replace(/<@!?(\d+)>/g, (raw, id: string) => {
            const mention = mentions.find(u => u.id === id);
            const name = nameOf(id) ?? mention?.global_name ?? mention?.username;
            return name ? `@${name}` : raw;
        })
        .replace(/<@&(\d+)>/g, (raw, id: string) => {
            const role = guildId && GuildStore.getGuild(guildId)?.roles?.find((r: { id: string; }) => r.id === id);
            return role ? `@${role.name}` : raw;
        })
        .replace(/<#(\d+)>/g, (raw, id: string) => {
            const name = ChannelStore.getChannel(id)?.name;
            return name ? `#${name}` : raw;
        })
        .replace(/<a?(:\w+:)\d+>/g, "$1");
}

function preview(message: SearchMessage, guildId: string | undefined) {
    const content = readable(message, guildId);
    if (content) return content.length > 400 ? `${content.slice(0, 400)}…` : content;
    if (message.attachments.length) return message.attachments.map(a => a.filename).join(", ");
    return message.embeds.length ? "Embed" : "Empty message";
}

function openSearch(userId: string, scope: Scope) {
    const name = nameOf(userId) ?? "this person";
    const messages: SearchMessage[] = [];
    let total = 0;
    let loading = false;
    let done = false;
    let error = "";

    const body = (): Equicord.UiNode => ({
        type: "scroll",
        maxHeight: 480,
        gap: 12,
        children: [
            { type: "text", text: total ? `${scope.label}, ${total} found` : scope.label, size: 12, color: "muted" },
            ...messages.map((message): Equicord.UiNode => ({
                type: "row",
                gap: 16,
                align: "center",
                justify: "between",
                children: [
                    {
                        type: "stack",
                        gap: 4,
                        flexGrow: 1,
                        children: [
                            { type: "text", text: `${scope.channelId ? "" : `#${ChannelStore.getChannel(message.channel_id)?.name ?? "unknown"}, `}${formatDateTime(Date.parse(message.timestamp))}`, size: 12, color: "muted" },
                            { type: "text", text: preview(message, scope.guildId), size: 14 },
                        ],
                    },
                    { type: "button", id: `jump-${message.id}`, label: "Jump", action: `jump:${message.id}` },
                ],
            })),
            ...(done && !messages.length ? [{ type: "text" as const, text: `${name} hasn't sent anything here that search can find.` }] : []),
            ...(error ? [{ type: "text" as const, text: error, color: "danger" as const }] : []),
            ...(done ? [] : [{ type: "button" as const, id: "load-more", label: loading ? "Searching..." : error ? "Try again" : "Load more", disabled: loading, action: "more" }]),
        ],
    });

    async function load() {
        if (loading || done) return;
        loading = true;
        error = "";
        modal.update({ body: body() });
        try {
            const { status, body: found } = await RestAPI.get<{ messages: SearchMessage[][]; total_results: number; }>({
                url: scope.guildId ? `/guilds/${scope.guildId}/messages/search` : `/channels/${scope.channelId}/messages/search`,
                query: {
                    author_id: userId,
                    channel_id: scope.guildId ? scope.channelId : undefined,
                    include_nsfw: true,
                    sort_by: "timestamp",
                    sort_order: "desc",
                    max_id: messages.at(-1)?.id,
                },
            });
            if (status === 202) {
                error = "Discord is still indexing this chat. Try again in a few seconds.";
            } else {
                const page = found.messages.flat().filter(m => m.author.id === userId);
                const fresh = page.filter(m => !messages.some(known => known.id === m.id));
                messages.push(...fresh);
                total = Math.max(total, found.total_results);
                done = page.length < PAGE_SIZE || !fresh.length;
            }
        } catch {
            error = "Couldn't search right now. Try again in a moment.";
        }
        loading = false;
        modal.update({ body: body() });
    }

    const modal = popup = openModal({
        title: `Messages from ${name}`,
        size: "lg",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "secondary" }],
        onAction(action) {
            if (action === "more") {
                load();
                return;
            }
            modal.close();
            const message = messages.find(m => action === `jump:${m.id}`);
            if (message) openChannel?.(message.channel_id, scope.guildId, message.id);
        },
    });
    load();
}

definePlugin({
    name: "SearchUserHere",
    description: "Right click someone to list the messages they sent in this channel, server or DM, and jump to any of them.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        "user-context"(children, { userId, channelId, guildId }) {
            if (!userId) return;
            const scopes = scopesFor(userId, channelId ?? SelectedChannelStore.getChannelId(), guildId);
            if (!scopes.length) return;
            const label = "Search Their Messages";
            children.push(scopes.length === 1
                ? { id: "vc-search-user-here", label, onClick: () => openSearch(userId, scopes[0]) }
                : { id: "vc-search-user-here", label, children: scopes.map(scope => ({ id: `vc-search-user-here-${scope.id}`, label: scope.label, onClick: () => openSearch(userId, scope) })) });
        },
    },

    stop() {
        popup?.close();
    },
});
