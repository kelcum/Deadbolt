import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const THREADS = [10, 11, 12];
const MAX_LISTED = 60;

const settings = definePluginSettings({
    includeMuted: {
        type: OptionType.BOOLEAN,
        description: "Also list threads you muted.",
        default: false,
    },
});

const muted = new Map<string, boolean>();

function readThreads(threads: Record<string, any>[] = []) {
    for (const { id, member } of threads) if (member) muted.set(id, member.muted === true);
}

function unreadThreads() {
    return equicord.stores.unreadChannels().flatMap(({ channel_id, message_id }) => {
        const thread = ChannelStore.getChannel(channel_id);
        return thread && THREADS.includes(thread.type) && (settings.store.includeMuted || !muted.get(channel_id)) ? [{ thread, last: timestampFromSnowflake(message_id) }] : [];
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
    settings,

    gateway: {
        READY({ guilds }: { guilds?: Record<string, any>[]; }) {
            for (const guild of guilds ?? []) readThreads(guild.threads);
        },
        GUILD_CREATE: ({ threads }: Record<string, any>) => readThreads(threads),
        THREAD_CREATE: (thread: Record<string, any>) => readThreads([thread]),
        THREAD_LIST_SYNC({ members }: { members?: Record<string, any>[]; }) {
            for (const member of members ?? []) muted.set(member.id, member.muted === true);
        },
        THREAD_MEMBER_UPDATE(member: Record<string, any>) {
            muted.set(member.id, member.muted === true);
        },
        THREAD_MEMBERS_UPDATE({ id, added_members }: { id: string; added_members?: Record<string, any>[]; }) {
            const me = added_members?.find(member => member.user_id === UserStore.getCurrentUser()?.id);
            if (me) muted.set(id, me.muted === true);
        },
    },

    stop() {
        muted.clear();
    },

    headerBarButton: {
        icon: "icons/Chat.svg",
        render() {
            const count = unreadThreads().length;
            return { icon: "icons/Chat.svg", label: "Unread Threads", tooltip: count ? `Unread Threads (${count})` : "Unread Threads", active: count > 0, onClick: openThreads };
        },
    },
});
