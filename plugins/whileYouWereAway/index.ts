import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore, UserStore, WindowStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

const CHECK_MS = 3000;

interface Entry {
    dms: number;
    mentions: number;
    replies: number;
    lastId?: string;
}

const settings = definePluginSettings({
    awayMinutes: {
        type: OptionType.SLIDER,
        description: "Show a summary when you come back after being away from Discord for this many minutes.",
        markers: [5, 10, 15, 30, 60, 120],
        default: 15,
    },
    onLaunch: {
        type: OptionType.BOOLEAN,
        description: "Also show a summary of your unread mentions and DMs when Discord starts.",
        default: true,
    },
    includeReplies: {
        type: OptionType.BOOLEAN,
        description: "Count replies to your messages even when they don't ping you.",
        default: true,
    },
});

let awaySince: number | undefined;
let launched = false;
let timer: ReturnType<typeof setInterval> | undefined;
let entries = new Map<string, Entry>();

const plural = (count: number, word: string, many = `${word}s`) => `${count} ${count === 1 ? word : many}`;
const total = ({ dms, mentions, replies }: Entry) => dms + mentions + replies;

function countText({ dms, mentions, replies }: Omit<Entry, "lastId">) {
    return [dms && plural(dms, "DM"), mentions && plural(mentions, "mention"), replies && plural(replies, "reply", "replies")].filter(Boolean).join(", ");
}

function nameOf(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "Unknown chat";
    if (channel.guild_id) return `#${channel.name} in ${GuildStore.getGuild(channel.guild_id)?.name ?? "a server"}`;
    if (channel.type === 3) return channel.name || "Group DM";
    const user = UserStore.getUser(channel.recipients?.[0]?.id ?? channel.recipient_ids?.[0]);
    return user?.global_name ?? user?.username ?? "Direct message";
}

function openSummary(list: [string, Entry][], since?: number) {
    const modal = openModal({
        title: "While you were away",
        size: "md",
        body: {
            type: "scroll",
            maxHeight: 420,
            gap: 12,
            children: [
                { type: "text", text: since ? `Mentions, DMs and replies since you left ${fromNow(since)}.` : "Your unread mentions and DMs from before Discord started.", size: 14, color: "muted" },
                ...list.map(([channelId, entry]): Equicord.UiNode => {
                    const text = entry.lastId && MessageStore.getMessage(channelId, entry.lastId)?.content;
                    return {
                        type: "row",
                        gap: 12,
                        align: "center",
                        children: [
                            {
                                type: "stack",
                                gap: 4,
                                flexGrow: 1,
                                children: [
                                    { type: "text", text: nameOf(channelId), weight: 600 },
                                    { type: "text", text: countText(entry), size: 12, color: "muted" },
                                    ...(text ? [{ type: "text" as const, text: text.length > 200 ? `${text.slice(0, 200)}…` : text, size: 14 }] : []),
                                ],
                            },
                            { type: "button", id: `away-${channelId}`, label: "Open", action: channelId },
                        ],
                    };
                }),
            ],
        },
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction(action) {
            modal.close();
            const entry = list.find(([channelId]) => channelId === action)?.[1];
            if (entry) openChannel?.(action, ChannelStore.getChannel(action)?.guild_id, entry.lastId);
        },
    });
}

function check() {
    if (!WindowStore.isFocused()) {
        if (awaySince === undefined) {
            awaySince = Date.now();
            entries = new Map();
        }
        return;
    }
    if (awaySince === undefined) return;
    const since = awaySince;
    awaySince = undefined;
    if (!entries.size || Date.now() - since < settings.store.awayMinutes * 60_000) return;

    const unread = new Set(equicord.stores.unreadChannels().map(({ channel_id }) => channel_id));
    summarize([...entries].filter(([channelId]) => unread.has(channelId)), since);
}

function summarize(found: [string, Entry][], since?: number) {
    const list = found.sort((a, b) => total(b[1]) - total(a[1]));
    if (!list.length) return;
    const sum = (key: "dms" | "mentions" | "replies") => list.reduce((count, [, entry]) => count + entry[key], 0);
    showNotification({
        title: "Welcome back",
        body: `You got ${countText({ dms: sum("dms"), mentions: sum("mentions"), replies: sum("replies") })}. Click to see them.`,
        onClick: () => openSummary(list, since),
    });
}

definePlugin({
    name: "WhileYouWereAway",
    description: "When you come back to Discord, sums up the mentions, DMs and replies you got while you were gone.",
    tags: ["Notifications", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        READY({ read_state }: Record<string, any>) {
            if (launched) return;
            launched = true;
            if (!settings.store.onLaunch) return;
            const found: [string, Entry][] = [];
            for (const { id, mention_count, read_state_type } of read_state?.entries ?? read_state ?? []) {
                const channel = !read_state_type && mention_count > 0 && ChannelStore.getChannel(id);
                if (channel) found.push([id, { dms: channel.guild_id ? 0 : mention_count, mentions: channel.guild_id ? mention_count : 0, replies: 0 }]);
            }
            summarize(found);
        },
        MESSAGE_CREATE(message: Record<string, any>) {
            const me = UserStore.getCurrentUser()?.id;
            if (awaySince === undefined || !me || message.author?.id === me) return;
            const isDm = !message.guild_id;
            const mentioned = message.mentions?.some((user: { id: string; }) => user.id === me);
            const reply = settings.store.includeReplies && message.referenced_message?.author?.id === me;
            if (!isDm && !mentioned && !reply) return;
            const entry = entries.get(message.channel_id) ?? { dms: 0, mentions: 0, replies: 0, lastId: message.id };
            entry[isDm ? "dms" : mentioned ? "mentions" : "replies"]++;
            entry.lastId = message.id;
            entries.set(message.channel_id, entry);
        },
    },

    start() {
        launched = Boolean(UserStore.getCurrentUser());
        timer = setInterval(check, CHECK_MS);
    },

    stop() {
        clearInterval(timer);
        awaySince = undefined;
        entries.clear();
    },
});
