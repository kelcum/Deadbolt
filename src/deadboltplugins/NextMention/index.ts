/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { ChannelStore, NavigationRouter, ReadStateStore, SelectedChannelStore, showToast } from "@webpack/common";

const settings = definePluginSettings({
    useKey: {
        type: OptionType.BOOLEAN,
        description: "Jump with Alt+M. You can also give it other keys in KeybindEditor.",
        default: true
    },
    oldestFirst: {
        type: OptionType.BOOLEAN,
        description: "Go to the oldest unread mention first. Turn off to go to the newest first.",
        default: true
    }
});

function waitingSince(channelId: string) {
    return ReadStateStore.getOldestUnreadTimestamp(channelId) || ReadStateStore.lastMessageTimestamp(channelId);
}

function jumpToNext() {
    const current = SelectedChannelStore.getChannelId();
    const ids = ReadStateStore.getMentionChannelIds()
        .filter(id => id !== current && ReadStateStore.getMentionCount(id) > 0 && ChannelStore.getChannel(id))
        .sort((a, b) => settings.store.oldestFirst ? waitingSince(a) - waitingSince(b) : waitingSince(b) - waitingSince(a));

    if (!ids.length) {
        showToast({ text: "No unread mentions left.", variant: "success" });
        return;
    }

    const channel = ChannelStore.getChannel(ids[0]);
    const messageId = ReadStateStore.getOldestUnreadMessageId(channel.id);
    NavigationRouter.transitionTo(`/channels/${channel.guild_id ?? "@me"}/${channel.id}${messageId ? `/${messageId}` : ""}`);
    if (ids.length > 1) showToast({ text: `${ids.length - 1} more ${ids.length === 2 ? "chat has" : "chats have"} unread mentions.`, variant: "default" });
}

function onKeyDown(e: KeyboardEvent) {
    if (!settings.store.useKey || e.repeat || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.code !== "KeyM") return;
    e.preventDefault();
    e.stopPropagation();
    jumpToNext();
}

export default definePlugin({
    name: "NextMention",
    description: "Press Alt+M to jump to your next unread mention in any server or DM, oldest first, until you've seen them all.",
    tags: ["Shortcuts", "Notifications"],
    authors: [Devs.K3],
    settings,

    toolboxActions: {
        "Jump to next mention": jumpToNext
    },

    start() {
        document.addEventListener("keydown", onKeyDown, true);
    },

    stop() {
        document.removeEventListener("keydown", onKeyDown, true);
    }
});
