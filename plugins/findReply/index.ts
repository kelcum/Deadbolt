import { addChannelToolbarButton } from "@api/HeaderBar";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openChannel, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const settings = definePluginSettings({
    includePings: {
        type: OptionType.BOOLEAN,
        description: "Will also search for messages that @ the author directly",
        default: false,
        restartNeeded: false,
    },
    includeAuthor: {
        type: OptionType.BOOLEAN,
        description: "Will also search for messages that reply to the author in general, not just that exact message",
        default: false,
        restartNeeded: false,
    },
    hideButtonIfNoReply: {
        type: OptionType.BOOLEAN,
        description: "Hides the button if there are no replies to the message",
        default: true,
        restartNeeded: true,
    },
});

interface ReplySession {
    channelId: string;
    guildId: string | null;
    replies: Record<string, any>[];
    index: number;
}

let session: ReplySession | null = null;
let pending: { channelId: string } | null = null;
const barCleanups: (() => void)[] = [];

function clearNavigator(): void {
    pending = null;
    session = null;
    while (barCleanups.length) barCleanups.pop()?.();
}

function jumpToCurrent(): void {
    if (!session) return;
    const reply = session.replies[session.index];
    if (!reply?.id) return;
    openChannel?.(reply.channel_id || session.channelId, session.guildId, reply.id);
}

function mountNavigator(next: ReplySession): void {
    clearNavigator();
    session = next;
    barCleanups.push(
        addChannelToolbarButton("find-reply-prev", () => {
            if (!session || session.replies.length <= 1) return null;
            return {
                icon: "icons/ChevronSmallLeft.svg",
                label: "Previous reply",
                tooltip: "Jump to previous reply",
                disabled: session.index <= 0,
                onClick() {
                    if (!session || session.index <= 0) return;
                    session.index--;
                    jumpToCurrent();
                },
            };
        }, 200),
        addChannelToolbarButton("find-reply-count", () => {
            if (!session || session.replies.length <= 1) return null;
            return {
                icon: "icons/ChatArrowRight.svg",
                label: `${session.index + 1}/${session.replies.length}`,
                showLabel: true,
                tooltip: "Jump to current reply",
                onClick: jumpToCurrent,
            };
        }, 201),
        addChannelToolbarButton("find-reply-next", () => {
            if (!session || session.replies.length <= 1) return null;
            return {
                icon: "icons/ChevronSmallRight.svg",
                label: "Next reply",
                tooltip: "Jump to next reply",
                disabled: session.index >= session.replies.length - 1,
                onClick() {
                    if (!session || session.index >= session.replies.length - 1) return;
                    session.index++;
                    jumpToCurrent();
                },
            };
        }, 202),
        addChannelToolbarButton("find-reply-close", () => {
            if (!session || session.replies.length <= 1) return null;
            return {
                icon: "icons/XSmall.svg",
                label: "Close reply navigator",
                tooltip: "Close reply navigator",
                onClick: clearNavigator,
            };
        }, 203),
    );
}

function compareSnowflakes(a: string, b: string): number {
    if (a.length !== b.length) return a.length - b.length;
    return a < b ? -1 : a > b ? 1 : 0;
}

function findRepliesInList(allInput: Record<string, any>[], targetId: string, target?: Record<string, any>): Record<string, any>[] {
    const all = allInput
        .filter(m => m && !m.deleted && typeof m.id === "string")
        .sort((a, b) => {
            if (typeof a.timestamp === "string" && typeof b.timestamp === "string" && a.timestamp !== b.timestamp) {
                return a.timestamp.localeCompare(b.timestamp);
            }
            return compareSnowflakes(String(a.id), String(b.id));
        });

    const targetAuthor = target?.author?.id;
    const byId = new Map<string, Record<string, any>>();
    for (const m of all) byId.set(m.id, m);

    const found: Record<string, any>[] = [];
    const seen = new Set<string>();

    for (const other of all) {
        if (compareSnowflakes(other.id, targetId) <= 0) continue;

        let matched = other.message_reference?.message_id === targetId;

        if (!matched && settings.store.includePings && targetAuthor) {
            const mentionedInArray = Array.isArray(other.mentions) && other.mentions.some((u: any) => u?.id === targetAuthor);
            const mentionedInContent = typeof other.content === "string" && (
                other.content.includes(`<@${targetAuthor}>`) || other.content.includes(`<@!${targetAuthor}>`)
            );
            if (mentionedInArray || mentionedInContent) matched = true;
        }

        if (!matched && settings.store.includeAuthor && targetAuthor) {
            const refId = other.message_reference?.message_id;
            const ref = other.referenced_message ?? (refId ? byId.get(refId) : undefined);
            if (ref?.author?.id === targetAuthor) matched = true;
        }

        if (matched && !seen.has(other.id)) {
            seen.add(other.id);
            found.push(other);
        }
    }

    return found;
}

function findReplies(channelId: string, targetId: string, target = MessageStore.getMessage(channelId, targetId)): Record<string, any>[] {
    return findRepliesInList(MessageStore.getMessages(channelId, 200), targetId, target);
}

definePlugin({
    name: "FindReply",
    description: "Jumps to the earliest reply to a message in a channel (lets you follow past conversations more easily).",
    tags: ["Chat", "Shortcuts"],
    authors: [Devs.newwares],
    settings,

    stop() {
        clearNavigator();
    },

    gateway: {
        "equicord:channel-select"(data: { channelId?: string; }) {
            if (data?.channelId && data.channelId !== (pending ?? session)?.channelId) {
                clearNavigator();
            }
        },
    },

    messagePopoverButton: {
        icon: "icons/ChatArrowRight.svg",
        render(message) {
            if (!message.id) return null;
            if (settings.store.hideButtonIfNoReply && !findReplies(message.channel_id, message.id, message).length) return null;
            return {
                label: "Jump to Reply",
                icon: "icons/ChatArrowRight.svg",
                async onClick(event) {
                    if (!event.channelId || !event.messageId) return;
                    clearNavigator();
                    const request = { channelId: event.channelId };
                    pending = request;
                    const needsAuthor = settings.store.includeAuthor || settings.store.includePings;
                    const target = needsAuthor && !message.author ? await getContextMessage(event) : message;
                    if (pending !== request) return;
                    let replies = findReplies(event.channelId, event.messageId, target);
                    if (!replies.length) {
                        try {
                            const res = await RestAPI.get<Record<string, any>[]>({
                                url: `/channels/${event.channelId}/messages`,
                                query: { after: event.messageId, limit: 100 },
                            });
                            if (Array.isArray(res.body) && res.body.length > 0) {
                                replies = findRepliesInList(res.body, event.messageId, target);
                            }
                        } catch {
                            // Fall through to "Couldn't find a reply."
                        }
                    }
                    if (pending !== request) return;
                    if (!replies.length) {
                        clearNavigator();
                        showToast?.("Couldn't find a reply.", "critical");
                        return;
                    }
                    const rawGuild = event.guildId || ChannelStore.getChannel(event.channelId)?.guild_id || null;
                    const guildId = rawGuild === "@me" ? null : rawGuild;
                    if (replies.length > 1) {
                        mountNavigator({ channelId: event.channelId, guildId, replies, index: 0 });
                    } else {
                        clearNavigator();
                    }
                    openChannel?.(replies[0].channel_id || event.channelId, guildId, replies[0].id);
                },
            };
        },
    },
});
