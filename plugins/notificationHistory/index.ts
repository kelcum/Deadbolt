import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const DM = 1;
const GROUP_DM = 3;

interface Entry {
    id: string;
    channelId: string;
    authorId: string;
    authorName: string;
    text: string;
}

const settings = definePluginSettings({
    maxEntries: {
        type: OptionType.SLIDER,
        description: "How many notifications to keep. The oldest ones drop off first.",
        markers: [50, 100, 200, 500],
        default: 100,
    },
    showCount: {
        type: OptionType.BOOLEAN,
        description: "Light up the bell when notifications arrived since you last opened it.",
        default: true,
    },
});

let entries: Entry[] = [];
let unseen = 0;
let modal: Equicord.CustomModalHandle | undefined;

function previewOf({ content, attachments, sticker_items, embeds }: Record<string, any>) {
    const text = content
        .replace(/<@!?(\d+)>/g, (_: string, id: string) => `@${UserStore.getUser(id)?.username ?? "someone"}`)
        .replace(/<#(\d+)>/g, (_: string, id: string) => `#${ChannelStore.getChannel(id)?.name ?? "channel"}`)
        .replace(/<@&\d+>/g, "@role")
        .replace(/<a?:(\w+):\d+>/g, ":$1:")
        .trim();
    if (text) return text.length > 300 ? `${text.slice(0, 300)}…` : text;
    if (attachments?.length) return "Sent an attachment.";
    if (sticker_items?.length) return "Sent a sticker.";
    return embeds?.length ? "Sent an embed." : "Sent a message.";
}

function placeOf(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "Unknown channel";
    if (channel.type === DM) return "Direct message";
    if (channel.type === GROUP_DM) return channel.name || "Group DM";
    return `#${channel.name} in ${GuildStore.getGuild(channel.guild_id)?.name ?? "a server"}`;
}

function buildBody(): Equicord.UiNode {
    if (!entries.length) return { type: "text", text: "No notifications yet. They show up here as Discord sends them." };
    return {
        type: "scroll",
        maxHeight: 440,
        gap: 12,
        children: entries.map(({ id, channelId, authorId, authorName, text }) => ({
            type: "row",
            gap: 12,
            align: "center",
            children: [
                { type: "avatar", userId: authorId, name: authorName, size: 32 },
                {
                    type: "stack",
                    gap: 4,
                    flexGrow: 1,
                    children: [
                        { type: "text", text: authorName, weight: 600 },
                        { type: "text", text: `${placeOf(channelId)}, ${fromNow(timestampFromSnowflake(id))}`, size: 12, color: "muted" },
                        { type: "text", text, size: 14 },
                    ],
                },
                { type: "button", id: `notification-jump-${id}`, label: "Jump", action: `jump:${id}` },
            ],
        })),
    };
}

function openHistory() {
    unseen = 0;
    modal?.close();
    modal = openModal({
        title: "Notification history",
        size: "md",
        body: buildBody(),
        footer: [
            { label: "Clear", action: "clear", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            if (action === "clear") {
                entries = [];
                modal?.update({ body: buildBody() });
                return;
            }
            modal?.close();
            const entry = entries.find(e => action === `jump:${e.id}`);
            if (entry) openChannel?.(entry.channelId, ChannelStore.getChannel(entry.channelId)?.guild_id, entry.id);
        },
        onClose() {
            modal = undefined;
        },
    });
}

definePlugin({
    name: "NotificationHistory",
    description: "Keeps a list of the notifications Discord showed you, so you can catch up on what you missed and jump to any of them.",
    tags: ["Notifications", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    headerBarButton: {
        icon: "icons/Bell.svg",
        render: () => ({
            icon: "icons/Bell.svg",
            label: "Notification history",
            tooltip: unseen ? `Notification history (${unseen} new)` : "Notification history",
            active: settings.store.showCount && unseen > 0,
            onClick: openHistory,
        }),
    },

    gateway: {
        "equicord:notification"({ channelId, messageId }: Equicord.MessageNotification) {
            const message = MessageStore.getMessage(channelId, messageId);
            if (!message || entries.some(e => e.id === messageId)) return;
            const { author } = message;
            entries = [{ id: messageId, channelId, authorId: author.id, authorName: author.global_name ?? author.username, text: previewOf(message) }, ...entries].slice(0, settings.store.maxEntries);
            unseen++;
        },
        MESSAGE_DELETE({ id }: { id: string; }) {
            const at = entries.findIndex(e => e.id === id);
            if (at < 0) return;
            entries = entries.filter(e => e.id !== id);
            if (at < unseen) unseen--;
        },
    },

    stop() {
        modal?.close();
        entries = [];
        unseen = 0;
    },
});
