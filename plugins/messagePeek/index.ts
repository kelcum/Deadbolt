import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore, PresenceStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { timestampFromSnowflake } from "../shared/snowflake";

const settings = definePluginSettings({
    hideMuted: {
        type: OptionType.BOOLEAN,
        description: "Hide message previews and timestamps for muted DMs and group chats.",
        default: false,
        onChange: () => refreshMemberListDecorators(),
    },
});

const mutedChannels = new Map<string, number>();
let timer: number | undefined;

function ingestGuildSettings(entry: Record<string, any>): void {
    if (entry?.guild_id || !Array.isArray(entry?.channel_overrides)) return;
    for (const override of entry.channel_overrides) {
        if (!override?.channel_id) continue;
        const endTime = Date.parse(override.mute_config?.end_time ?? "");
        if (override.muted && !(endTime <= Date.now())) mutedChannels.set(String(override.channel_id), endTime || Infinity);
        else mutedChannels.delete(String(override.channel_id));
    }
}

function formatRelativeTime(timestamp: number): string {
    const diff = Date.now() - timestamp;
    const minutes = Math.floor(diff / 60000);
    const hours = Math.floor(diff / 3600000);
    const days = Math.floor(diff / 86400000);

    if (days >= 365) return `${Math.floor(days / 365)}y`;
    if (days >= 30) return `${Math.floor(days / 30)}mo`;
    if (days > 0) return `${days}d`;
    if (hours > 0) return `${hours}h`;
    return `${Math.max(1, minutes)}m`;
}

definePlugin({
    name: "MessagePeek",
    description: "Shows the last message preview and timestamp in the Direct Messages list.",
    tags: ["Appearance", "Chat"],
    authors: [Devs.prism, EquicordDevs.justjxke],
    settings,

    start() {
        GuildStore.getGuildSettings().forEach(ingestGuildSettings);
        timer = setInterval(() => refreshMemberListDecorators(), 60000);
    },

    renderMemberListDecorator({ channel, type, user }) {
        if (type !== "dm" || !channel?.id) return null;
        const channelId = String(channel.id);
        const muted = settings.store.hideMuted && (mutedChannels.get(channelId) ?? 0) > Date.now();
        const recent = muted ? undefined : MessageStore.getMessages(channelId, 1)[0];
        const last = muted ? undefined : channel.last_message_id;
        const id = last && (!recent || BigInt(last) > BigInt(recent.id)) ? last : recent?.id;
        const timestamp = id ? timestampFromSnowflake(id) : 0;
        const items: Equicord.MemberListDecoration[] = [];
        if (timestamp) items.push({ text: formatRelativeTime(timestamp) });
        if (user?.id && Date.now() - timestamp > 3600000) {
            const presence = PresenceStore.getPresence(user.id);
            const activity = presence?.activities?.find((a: any) => a.type === 4 ? a.state : a.name);
            if (activity && presence?.status !== "offline" && presence?.status !== "invisible") {
                const text = activity.type === 4 ? activity.state : activity.name;
                return [...items, { belowName: true, text: String(text).slice(0, 32) }];
            }
        }
        if (muted) return null;
        const message = id && id !== recent?.id ? MessageStore.getMessage(channelId, id) : recent;
        if (!message || message.deleted) {
            const recipients = channel.recipient_ids ?? channel.recipients;
            if (channel.type === 3 && recipients?.length) items.push({ belowName: true, text: (recipients.length + 1) + " Members" });
            return items;
        }

        const author = message.author;
        const name = author?.id && author.id === UserStore.getCurrentUser()?.id ? "You"
            : (author?.id && RelationshipStore.getRelationship(author.id)?.nickname) || author?.global_name || author?.username;
        let text = String(message.content ?? "").replace(/\|\|[\s\S]*?(?:\|\||$)/g, "[spoiler]").replace(/\s+/g, " ").trim();
        let icon: string | undefined;
        if (/https?:\/\/(?:\S+\.gif|(?:www\.)?(?:tenor|giphy|klipy)\.com\/)/i.test(text)) {
            text = "sent a GIF";
            icon = "icons/Image.svg";
        } else if (!text && message.flags & 8192) {
            text = "voice message";
            icon = "icons/Microphone.svg";
        } else if (!text && message.attachments?.length) {
            const types = new Set<string>(message.attachments.map((a: any) => {
                const type = a.content_type ?? "";
                if (type === "image/gif") return "GIF";
                if (type.startsWith("image/")) return "image";
                return type.startsWith("video/") ? "video" : "file";
            }));
            const kind = types.size === 1 ? [...types][0] : "file";
            const count = message.attachments.length;
            text = count + " " + kind + (count === 1 ? "" : "s");
            icon = kind === "file" ? "icons/Link.svg" : "icons/Image.svg";
        } else if (!text && message.sticker_items?.length) {
            text = message.sticker_items[0].name;
            icon = "icons/Sticker.svg";
        }
        if (!text) return items;
        const preview = name ? name + ": " + text : text;
        const chars = Array.from(preview);
        items.push({
            belowName: true, icon, size: 12,
            text: chars.length > 32 ? chars.slice(0, 31).join("") + "…" : preview,
        });
        return items;
    },

    stop() {
        if (timer !== undefined) clearInterval(timer);
        timer = undefined;
        mutedChannels.clear();
    },

    gateway: {
        READY(data: { user_guild_settings?: { entries?: Record<string, any>[]; } | Record<string, any>[]; }) {
            mutedChannels.clear();
            const entries = Array.isArray(data?.user_guild_settings) ? data.user_guild_settings : data?.user_guild_settings?.entries ?? [];
            for (const entry of entries) ingestGuildSettings(entry);
            refreshMemberListDecorators();
        },
        USER_GUILD_SETTINGS_UPDATE(entry: Record<string, any>) {
            ingestGuildSettings(entry);
            if (!entry.guild_id) refreshMemberListDecorators();
        },
        MESSAGE_CREATE: refreshDm,
        MESSAGE_UPDATE: refreshDm,
        MESSAGE_DELETE: refreshDm,
        MESSAGE_DELETE_BULK: refreshDm,
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            const channel = ChannelStore.getChannel(channelId);
            if (channel?.type === 1 || channel?.type === 3) refreshMemberListDecorators();
        },
    },
});

function refreshDm(message: Record<string, any>) {
    if (!message?.guild_id && message?.channel_id) refreshMemberListDecorators();
}
