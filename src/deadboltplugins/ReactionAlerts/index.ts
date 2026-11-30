/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { getUniqueUsername } from "@utils/discord";
import definePlugin, { OptionType } from "@utils/types";
import { ChannelStore, IconUtils, MessageActions, MessageStore, SelectedChannelStore, SnowflakeUtils, UserStore, WindowStore } from "@webpack/common";

interface ReactionAdd {
    optimistic: boolean;
    burst: boolean;
    channelId: string;
    messageId: string;
    messageAuthorId?: string;
    userId: string;
    emoji: { id: string | null; name: string; };
}

const seen = new Set<string>();

const settings = definePluginSettings({
    maxAgeHours: {
        type: OptionType.SLIDER,
        description: "Only alert for reactions on messages you sent within this many hours.",
        markers: [1, 6, 12, 24, 72, 168],
        default: 24,
        stickToMarkers: true
    },
    skipOpenChannel: {
        type: OptionType.BOOLEAN,
        description: "Skip reactions in the channel you have open while Discord is focused.",
        default: true
    }
});

export default definePlugin({
    name: "ReactionAlerts",
    description: "Notifies you when someone reacts to one of your recent messages.",
    tags: ["Notifications", "Reactions"],
    authors: [Devs.K3],
    settings,

    flux: {
        MESSAGE_REACTION_ADD({ optimistic, channelId, messageId, messageAuthorId, userId, emoji, burst }: ReactionAdd) {
            const me = UserStore.getCurrentUser().id;
            if (optimistic || userId === me) return;
            const authorId = messageAuthorId ?? MessageStore.getMessage(channelId, messageId)?.author.id;
            if (authorId !== me) return;
            if (Date.now() - SnowflakeUtils.extractTimestamp(messageId) > settings.store.maxAgeHours * 3_600_000) return;
            if (settings.store.skipOpenChannel && WindowStore.isFocused() && SelectedChannelStore.getChannelId() === channelId) return;

            const key = `${messageId}:${userId}:${emoji.id ?? emoji.name}`;
            if (seen.has(key)) return;
            if (seen.size > 500) seen.clear();
            seen.add(key);

            const user = UserStore.getUser(userId);
            const channel = ChannelStore.getChannel(channelId);
            const where = channel?.name ? ` in #${channel.name}` : "";
            const text = MessageStore.getMessage(channelId, messageId)?.content.trim();
            showNotification({
                title: `${user ? getUniqueUsername(user) : "Someone"} reacted ${emoji.id ? `:${emoji.name}:` : emoji.name}${burst ? " with a super reaction" : ""}${where}`,
                body: text ? (text.length > 120 ? `${text.slice(0, 120)}…` : text) : "To your message.",
                icon: user ? IconUtils.getUserAvatarURL(user) : undefined,
                onClick: () => MessageActions.jumpToMessage({ channelId, messageId, flash: true, jumpType: "INSTANT" })
            });
        }
    },

    stop() {
        seen.clear();
    }
});
