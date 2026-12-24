import { RestAPI } from "@api/RestAPI";
import { ChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin from "@utils/types";

const PAGE_SIZE = 25;

let modal: Equicord.CustomModalHandle | undefined;

function openSearch(channel: Record<string, any>, query: string) {
    const content = query.includes(" ") ? `"${query.replaceAll("\"", "")}"` : query;
    const messages: Record<string, any>[] = [];
    let total = 0;
    let loading = false;
    let done = false;
    let error = "";

    const body = (): Equicord.UiNode => ({
        type: "scroll",
        id: "search-selection",
        maxHeight: 480,
        gap: 12,
        children: [
            ...(total ? [{ type: "text" as const, text: `${total} found`, size: 12, color: "muted" }] : []),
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
                            { type: "text", text: `${UserStore.getUser(message.author.id)?.global_name ?? message.author.global_name ?? message.author.username}, ${formatDateTime(Date.parse(message.timestamp))}`, size: 12, color: "muted" },
                            { type: "text", text: message.content.slice(0, 400) || message.attachments?.map((a: any) => a.filename).join(", ") || "Embed", size: 14 },
                        ],
                    },
                    { type: "button", id: `jump-${message.id}`, label: "Jump", action: `jump:${message.id}` },
                ],
            })),
            ...(done && !messages.length ? [{ type: "text" as const, text: "No results found." }] : []),
            ...(error ? [{ type: "text" as const, text: error, color: "danger" }] : []),
            ...(done ? [] : [{ type: "button" as const, id: "load-more", label: loading ? "Searching..." : error ? "Try again" : "Load more", disabled: loading, action: "more" }]),
        ],
    });

    async function load() {
        if (loading || done) return;
        loading = true;
        error = "";
        view.update({ body: body() });
        try {
            const { status, body: found } = await RestAPI.get<{ messages: Record<string, any>[][]; total_results: number; }>({
                url: channel.guild_id ? `/guilds/${channel.guild_id}/messages/search` : `/channels/${channel.id}/messages/search`,
                query: {
                    content,
                    channel_id: channel.guild_id ? channel.id : undefined,
                    include_nsfw: true,
                    sort_by: "timestamp",
                    sort_order: "desc",
                    max_id: messages.at(-1)?.id,
                },
            });
            if (status === 202) {
                error = "Discord is still indexing this chat. Try again in a few seconds.";
            } else {
                const page = found.messages.flat();
                const fresh = page.filter(m => !messages.some(known => known.id === m.id));
                messages.push(...fresh);
                total = Math.max(total, found.total_results);
                done = found.messages.length < PAGE_SIZE || !fresh.length;
            }
        } catch {
            error = "Couldn't search right now. Try again in a moment.";
        }
        loading = false;
        view.update({ body: body() });
    }

    const view = openModal({
        title: `Search for “${query.length > 30 ? `${query.slice(0, 30)}…` : query}”`,
        size: "lg",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "secondary" }],
        onAction(action) {
            if (action === "more") return void load();
            view.close();
            const message = messages.find(m => action === `jump:${m.id}`);
            if (message) openChannel?.(message.channel_id, channel.guild_id, message.id);
        },
    });
    modal = view;
    load();
}

definePlugin({
    name: "SearchSelection",
    description: "Select text in a message, right click it and pick Search to look for it in this channel.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        message(children, { channelId, selectedText }) {
            const text = selectedText?.replace(/\s+/g, " ").trim();
            if (!channelId || !text || text.length > 200) return;
            const channel = ChannelStore.getChannel(channelId) ?? { id: channelId };
            const label = text.length > 30 ? `${text.slice(0, 30)}…` : text;
            children.push([{ id: "vc-search-selection", label: `Search for “${label}”`, onClick: () => openSearch(channel, text) }]);
        },
    },

    stop() {
        modal?.close();
        modal = undefined;
    },
});
