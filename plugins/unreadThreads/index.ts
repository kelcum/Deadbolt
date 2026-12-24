import { ChannelStore, GuildStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const THREADS = [10, 11, 12];
const MAX_LISTED = 60;

function unreadThreads() {
    return equicord.stores.unreadChannels().flatMap(({ channel_id, message_id }) => {
        const thread = ChannelStore.getChannel(channel_id);
        return thread && THREADS.includes(thread.type) ? [{ thread, last: timestampFromSnowflake(message_id) }] : [];
    }).sort((a, b) => b.last - a.last);
}

function openThreads() {
    const threads = unreadThreads();
    const modal = openModal({
        title: "Unread Threads",
        size: "md",
        body: threads.length
            ? {
                type: "stack",
                gap: 12,
                children: [
                    { type: "text", text: `${threads.length} joined thread${threads.length === 1 ? "" : "s"} with new messages${threads.length > MAX_LISTED ? `, showing the newest ${MAX_LISTED}` : ""}`, size: 12, color: "muted" },
                    {
                        type: "scroll",
                        maxHeight: 420,
                        gap: 8,
                        children: threads.slice(0, MAX_LISTED).map(({ thread, last }) => {
                            const parent = ChannelStore.getChannel(thread.parent_id);
                            return {
                                type: "row",
                                gap: 8,
                                align: "center",
                                children: [
                                    {
                                        type: "stack",
                                        gap: 2,
                                        flexGrow: 1,
                                        children: [
                                            { type: "text", text: thread.name, weight: 600 },
                                            { type: "text", text: `${GuildStore.getGuild(thread.guild_id)?.name ?? "Unknown server"}${parent ? `, #${parent.name}` : ""}, ${fromNow(last)}`, size: 12, color: "muted" },
                                        ],
                                    },
                                    { type: "button", id: `thread-open-${thread.id}`, label: "Open", action: `open:${thread.id}` },
                                ],
                            };
                        }),
                    },
                ],
            }
            : { type: "text", text: "You're all caught up on your threads.", color: "muted" },
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction(action) {
            modal.close();
            const id = action.split(":")[1];
            if (id) openChannel?.(id, ChannelStore.getChannel(id)?.guild_id);
        },
    });
}

definePlugin({
    name: "UnreadThreads",
    description: "Lists every thread you joined that has unread messages, across all servers, behind a button in the top bar.",
    tags: ["Servers", "Utility"],
    authors: [DeadboltDevs.K3],

    headerBarButton: {
        icon: "icons/Chat.svg",
        render: () => ({ icon: "icons/Chat.svg", label: "Unread Threads", tooltip: "Unread Threads", onClick: openThreads }),
    },
});
