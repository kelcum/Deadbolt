import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    shiftClick: {
        type: OptionType.BOOLEAN,
        description: "Shift click a message to start the range, then shift click another to copy it.",
        default: true,
    },
    timestamps: {
        type: OptionType.BOOLEAN,
        description: "Put the date and time in front of each message.",
        default: true,
    },
    attachments: {
        type: OptionType.BOOLEAN,
        description: "List attachment links under the message they came with.",
        default: true,
    }
});

let start: { channelId: string; id: string; } | null = null;

function nameOf(userId: string, guildId: string | undefined) {
    const user = UserStore.getUser(userId);
    const member = guildId ? GuildStore.getGuild(guildId)?.members?.find((m: any) => (m.user?.id ?? m.user_id) === userId) : undefined;
    return member?.nick || user?.global_name || user?.username;
}

function plainContent(content: string, guildId: string | undefined) {
    return content
        .replace(/<@!?(\d+)>/g, (m, id: string) => {
            const name = nameOf(id, guildId);
            return name ? `@${name}` : m;
        })
        .replace(/<#(\d+)>/g, (m, id: string) => {
            const channel = ChannelStore.getChannel(id);
            return channel ? `#${channel.name}` : m;
        })
        .replace(/<a?(:\w+:)\d+>/g, "$1");
}

function formatMessage(message: Record<string, any>, guildId: string | undefined) {
    const { timestamps, attachments } = settings.store;
    const name = nameOf(message.author.id, guildId) ?? message.author.username;
    const prefix = timestamps ? `[${formatDateTime(Date.parse(message.timestamp))}] ` : "";
    const lines = [`${prefix}${name}: ${plainContent(message.content ?? "", guildId)}`.trimEnd()];
    if (attachments) for (const file of message.attachments ?? []) lines.push(`    ${file.filename}: ${file.url}`);
    return lines.join("\n");
}

function setStart(channelId: string, id: string) {
    start = { channelId, id };
    showToast?.("Range start set. Now pick the last message to copy.");
}

function copyRange(channelId: string, endId: string) {
    if (!start) return;
    const [from, to] = [BigInt(start.id), BigInt(endId)].sort((a, b) => (a < b ? -1 : 1));
    const picked = MessageStore.getMessages(channelId, 256)
        .filter(message => BigInt(message.id) >= from && BigInt(message.id) <= to)
        .sort((a, b) => (BigInt(a.id) < BigInt(b.id) ? -1 : 1));
    start = null;

    if (picked[0]?.id !== String(from) || picked.at(-1)?.id !== String(to)) {
        showToast?.("The start message isn't loaded anymore, pick the range again.", "critical");
        return;
    }

    const kept = picked.filter(m => m.content || m.attachments?.length);
    const guildId = ChannelStore.getChannel(channelId)?.guild_id;
    copyToClipboard?.(kept.map(message => formatMessage(message, guildId)).join("\n"));
    showToast?.(kept.length === 1 ? "Copied 1 message." : `Copied ${kept.length} messages.`, "success");
}

const messageContextMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId, messageId }) => {
    if (!channelId || !messageId) return;
    if (start?.channelId !== channelId || start.id === messageId) {
        children.push({ id: "vc-copy-range-start", label: "Start Copy Range Here", onClick: () => setStart(channelId, messageId) });
        return;
    }
    children.push(
        { id: "vc-copy-range-end", label: "Copy Range To Here", onClick: () => copyRange(channelId, messageId) },
        { id: "vc-copy-range-cancel", label: "Cancel Copy Range", onClick: () => { start = null; } },
    );
};

definePlugin({
    name: "CopyMessageRange",
    description: "Shift click two messages, or use the right click menu, to copy everything between them as a plain text transcript.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        message: messageContextMenu,
    },

    onMessageClick(message, channel, event) {
        if (!settings.store.shiftClick || !event.shiftKey || event.ctrlKey || event.altKey || event.metaKey) return;
        if (start && start.channelId === channel.id && start.id !== message.id) copyRange(channel.id, message.id);
        else setStart(channel.id, message.id);
    },

    stop() {
        start = null;
    }
});
