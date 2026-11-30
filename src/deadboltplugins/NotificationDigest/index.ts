/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { pluralize } from "@utils/misc";
import definePlugin, { OptionType } from "@utils/types";
import { findByCodeLazy } from "@webpack";
import { ChannelRouter, ChannelStore, GuildStore, UserStore } from "@webpack/common";

const BUSY_WINDOW_MS = 60_000;

interface RawMessage {
    channel_id: string;
    author: { id: string; };
    mentions?: { id: string; }[];
    mention_roles?: string[];
    mention_everyone?: boolean;
}

const shouldNotify: (message: RawMessage, channelId: string) => boolean = findByCodeLazy(".SUPPRESS_NOTIFICATIONS))return!1");

const settings = definePluginSettings({
    busyAfter: {
        type: OptionType.SLIDER,
        description: "A channel counts as busy after this many notifications in one minute.",
        markers: [2, 3, 4, 5, 8, 10],
        default: 3,
        stickToMarkers: true
    },
    intervalMinutes: {
        type: OptionType.SLIDER,
        description: "How often to send the summary, in minutes.",
        markers: [1, 2, 5, 10, 15, 30],
        default: 5,
        stickToMarkers: true
    }
});

const recent = new Map<string, number[]>();
const pending = new Map<string, number>();
let timer: ReturnType<typeof setTimeout> | undefined;

function isForMe(message: RawMessage, me: string) {
    return !ChannelStore.getChannel(message.channel_id)?.guild_id || !!message.mention_everyone || !!message.mention_roles?.length || !!message.mentions?.some(u => u.id === me);
}

function flush() {
    timer = undefined;
    if (!pending.size) return;
    const rows = [...pending].sort((a, b) => b[1] - a[1]);
    pending.clear();
    const total = rows.reduce((n, [, c]) => n + c, 0);
    const label = ([id, count]: [string, number]) => {
        const channel = ChannelStore.getChannel(id);
        const guild = channel?.guild_id ? GuildStore.getGuild(channel.guild_id) : null;
        return `#${channel?.name ?? "unknown"}${guild ? ` (${guild.name})` : ""}: ${count}`;
    };
    showNotification({
        title: `${pluralize(total, "message")} in busy channels`,
        body: rows.slice(0, 5).map(label).join("\n") + (rows.length > 5 ? `\nand ${pluralize(rows.length - 5, "more channel")}` : ""),
        onClick: () => ChannelRouter.transitionToChannel(rows[0][0])
    });
}

export default definePlugin({
    name: "NotificationDigest",
    description: "When a channel gets busy, its notifications are held back and bundled into one summary every few minutes. Mentions and DMs still come through right away.",
    tags: ["Notifications"],
    authors: [Devs.K3],
    settings,

    patches: [
        {
            find: '"NotificationStore"',
            replacement: {
                match: /(?<=MESSAGE_CREATE:function\(\i\)\{)/,
                replace: "if($self.hold(arguments[0]))return!1;"
            }
        }
    ],

    hold({ message, optimistic }: { message?: RawMessage; optimistic?: boolean; }) {
        if (!message || optimistic) return false;
        const me = UserStore.getCurrentUser().id;
        if (message.author.id === me || isForMe(message, me) || !shouldNotify(message, message.channel_id)) return false;

        const now = Date.now();
        const times = (recent.get(message.channel_id) ?? []).filter(t => now - t < BUSY_WINDOW_MS);
        times.push(now);
        recent.set(message.channel_id, times);
        if (times.length <= settings.store.busyAfter && !pending.has(message.channel_id)) return false;

        pending.set(message.channel_id, (pending.get(message.channel_id) ?? 0) + 1);
        timer ??= setTimeout(flush, settings.store.intervalMinutes * 60_000);
        return true;
    },

    stop() {
        if (timer !== undefined) clearTimeout(timer);
        timer = undefined;
        recent.clear();
        pending.clear();
    }
});
