import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore, SelectedChannelStore, UserStore, WindowStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

interface ReactionAdd {
    burst?: boolean;
    channel_id: string;
    guild_id?: string;
    message_id: string;
    message_author_id?: string;
    user_id: string;
    emoji: { id: string | null; name: string; };
}

const seen = new Set<string>();

const settings = definePluginSettings({
    maxAgeHours: {
        type: OptionType.SLIDER,
        description: "Only alert for reactions on messages you sent within this many hours.",
        markers: [1, 6, 12, 24, 72, 168],
        default: 24,
        stickToMarkers: true,
    },
    skipOpenChannel: {
        type: OptionType.BOOLEAN,
        description: "Skip reactions in the channel you have open while Discord is focused.",
        default: true,
    }
});

definePlugin({
    name: "ReactionAlerts",
    description: "Notifies you when someone reacts to one of your recent messages.",
    tags: ["Notifications", "Reactions"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        MESSAGE_REACTION_ADD({ channel_id: channelId, guild_id: guildId, message_id: messageId, message_author_id: messageAuthorId, user_id: userId, emoji, burst }: ReactionAdd) {
            const me = UserStore.getCurrentUser()?.id;
            if (!me || userId === me) return;
            const authorId = messageAuthorId ?? MessageStore.getMessage(channelId, messageId)?.author?.id;
            if (authorId !== me) return;
            if (Date.now() - timestampFromSnowflake(messageId) > settings.store.maxAgeHours * 3_600_000) return;
            if (settings.store.skipOpenChannel && WindowStore.isFocused() && SelectedChannelStore.getChannelId() === channelId) return;

            const key = `${messageId}:${userId}:${emoji.id ?? emoji.name}`;
            if (seen.has(key)) return;
            if (seen.size > 500) seen.clear();
            seen.add(key);

            const user = UserStore.getUser(userId);
            const channel = ChannelStore.getChannel(channelId);
            const where = channel?.name ? ` in #${channel.name}` : "";
            const text = MessageStore.getMessage(channelId, messageId)?.content?.trim();
            showNotification({
                title: `${user?.username ?? "Someone"} reacted ${emoji.id ? `:${emoji.name}:` : emoji.name}${burst ? " with a super reaction" : ""}${where}`,
                body: text ? (text.length > 120 ? `${text.slice(0, 120)}…` : text) : "To your message.",
                icon: user?.avatar ? `https://cdn.discordapp.com/avatars/${userId}/${user.avatar}.png` : undefined,
                onClick: () => { openChannel?.(channelId, guildId, messageId); },
            });
        }
    },

    stop() {
        seen.clear();
    }
});
