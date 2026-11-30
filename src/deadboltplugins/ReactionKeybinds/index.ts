/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { ChannelStore, Constants, MessageStore, PendingReplyStore, PermissionsBits, PermissionStore, RestAPI, SelectedChannelStore, showToast } from "@webpack/common";

const settings = definePluginSettings({
    emojis: {
        type: OptionType.STRING,
        description: "Emojis for Alt+1 to Alt+9, separated by spaces.",
        default: "👍 ❤️ 😂 😮 😢 🔥 👀 ✅ ❌"
    }
});

function onKeyDown(e: KeyboardEvent) {
    if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || !/^Digit[1-9]$/.test(e.code)) return;
    const emoji = settings.store.emojis.trim().split(/\s+/)[Number(e.code.slice(5)) - 1];
    const channelId = SelectedChannelStore.getChannelId();
    if (!emoji || !channelId) return;
    const message = PendingReplyStore.getPendingReply(channelId)?.message ?? MessageStore.getLastMessage(channelId);
    if (!message) return;
    e.preventDefault();

    const channel = ChannelStore.getChannel(channelId);
    if (channel.guild_id && !PermissionStore.can(PermissionsBits.ADD_REACTIONS, channel)) {
        showToast({ text: "You can't add reactions in this channel.", variant: "critical" });
        return;
    }
    const reacted = message.reactions.some(r => r.me && r.emoji.name === emoji && !r.emoji.id);
    const url = Constants.Endpoints.REACTION(channelId, message.id, encodeURIComponent(emoji), "@me");
    (reacted ? RestAPI.del({ url }) : RestAPI.put({ url })).catch(() => showToast({ text: "Couldn't react to that message.", variant: "critical" }));
}

export default definePlugin({
    name: "ReactionKeybinds",
    description: "Press Alt+1 to Alt+9 to react with your favorite emojis to the latest message, or to the one you are replying to. Press again to remove it.",
    tags: ["Reactions", "Shortcuts"],
    authors: [Devs.K3],
    settings,

    start() {
        document.addEventListener("keydown", onKeyDown);
    },

    stop() {
        document.removeEventListener("keydown", onKeyDown);
    }
});
