/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { ChannelStore, MessageStore, PrivateChannelSortStore, SelectedChannelStore, UserStore } from "@webpack/common";

interface MentionResult {
    record: { id: string; };
}

function recentPeople() {
    const me = UserStore.getCurrentUser().id;
    const order = new Map<string, number>();
    const add = (id: string | undefined) => {
        if (id && id !== me && !order.has(id)) order.set(id, order.size);
    };
    const channelId = SelectedChannelStore.getChannelId();
    if (channelId) {
        const authors: string[] = [];
        MessageStore.getMessages(channelId).forEach(m => { authors.push(m.author.id); });
        authors.reverse().forEach(add);
    }
    for (const id of PrivateChannelSortStore.getPrivateChannelIds()) {
        const channel = ChannelStore.getChannel(id);
        if (channel?.isDM()) add(channel.getRecipientId());
    }
    return order;
}

export default definePlugin({
    name: "MentionRecentFirst",
    description: "Puts people who spoke recently in this chat, then people you DM, at the top of @ mention suggestions.",
    tags: ["Chat"],
    authors: [Devs.K3],

    patches: [
        {
            find: "queryMentionResults(",
            replacement: {
                match: /(?<=\{users:)\i(?=,globals:)/,
                replace: "$self.rank($&)"
            }
        }
    ],

    rank(users: MentionResult[]) {
        if (users.length < 2) return users;
        const order = recentPeople();
        return users
            .map((user, index) => ({ user, index, rank: order.get(user.record.id) ?? Infinity }))
            .sort((a, b) => a.rank - b.rank || a.index - b.index)
            .map(r => r.user);
    }
});
