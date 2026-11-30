/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import * as DataStore from "@api/DataStore";
import ErrorBoundary from "@components/ErrorBoundary";
import { Text } from "@components/Text";
import { Devs } from "@utils/constants";
import { proxyLazy } from "@utils/lazy";
import definePlugin from "@utils/types";
import { findComponentByCodeLazy } from "@webpack";
import { ChannelStore, GuildStore, lodash, moment, SnowflakeUtils, UserStore, zustandCreate } from "@webpack/common";

const STORE_KEY = "WhoIsThis_firstSeen";

const Section = findComponentByCodeLazy("headingVariant:", '"section"', "headingIcon:");

type FirstSeen = Record<string, [at: number, channelId: string]>;

interface SeenStore {
    <T>(selector: (state: { seen: FirstSeen; }) => T): T;
    getState(): { seen: FirstSeen; };
    setState(state: { seen: FirstSeen; }): void;
}

const useSeen: SeenStore = proxyLazy(() => zustandCreate(() => ({ seen: {} })));
const save = proxyLazy(() => lodash.throttle(() => DataStore.set(STORE_KEY, useSeen.getState().seen), 30_000));

function remember(entries: [userId: string, at: number, channelId: string][]) {
    const { seen } = useSeen.getState();
    const me = UserStore.getCurrentUser().id;
    let next: FirstSeen | undefined;
    for (const [userId, at, channelId] of entries) {
        if (userId === me || (seen[userId] && seen[userId][0] <= at)) continue;
        next ??= { ...seen };
        next[userId] = [at, channelId];
    }
    if (!next) return;
    useSeen.setState({ seen: next });
    save();
}

function where(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "";
    if (!channel.guild_id) return " in your DMs";
    const guild = GuildStore.getGuild(channel.guild_id);
    return ` in #${channel.name}${guild ? ` (${guild.name})` : ""}`;
}

const WhoSection = ErrorBoundary.wrap(({ userId, isSideBar }: { userId: string; isSideBar: boolean; }) => {
    const first = useSeen(s => s.seen[userId]);
    if (UserStore.getCurrentUser().id === userId) return null;
    const created = SnowflakeUtils.extractTimestamp(userId);

    return (
        <Section
            heading="Who Is This"
            headingVariant={isSideBar ? "text-xs/semibold" : "text-xs/medium"}
            headingColor={isSideBar ? "text-strong" : "text-default"}
        >
            <Text size="sm">{first ? `You first saw them ${moment(first[0]).format("LL")}${where(first[1])}.` : "You haven't seen them talk yet."}</Text>
            <Text size="sm">Account made {moment(created).fromNow()}, on {moment(created).format("LL")}.</Text>
        </Section>
    );
}, { noop: true });

export default definePlugin({
    name: "WhoIsThis",
    description: "Adds a profile section saying when and where you first saw someone talk, plus how old their account is.",
    tags: ["Friends", "Utility"],
    authors: [Devs.K3],

    renderProfileSection: {
        render: WhoSection,
        priority: 0
    },

    flux: {
        MESSAGE_CREATE({ message, optimistic }: { message: { author: { id: string; }; channel_id: string; timestamp: string; }; optimistic: boolean; }) {
            if (!optimistic) remember([[message.author.id, new Date(message.timestamp).getTime(), message.channel_id]]);
        },
        LOAD_MESSAGES_SUCCESS({ channelId, messages }: { channelId: string; messages: { author: { id: string; }; timestamp: string; }[]; }) {
            remember(messages.map(m => [m.author.id, new Date(m.timestamp).getTime(), channelId]));
        }
    },

    async start() {
        useSeen.setState({ seen: await DataStore.get<FirstSeen>(STORE_KEY) ?? {} });
    },

    stop() {
        save.flush();
    }
});
