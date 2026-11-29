/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { HeaderBarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin, { OptionType } from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { ActiveJoinedThreadsStore, ChannelRouter, ChannelStore, Clickable, GuildStore, JoinedThreadsStore, Modal, openModal, ReadStateStore, SnowflakeUtils, useStateFromStores } from "@webpack/common";

const cl = classNameFactory("vc-unreadthreads-");

const settings = definePluginSettings({
    includeMuted: {
        type: OptionType.BOOLEAN,
        description: "Also list threads you muted.",
        default: false
    }
});

function unreadThreadIds() {
    const { includeMuted } = settings.store;
    const rows: { id: string; last: number; mentions: number; }[] = [];
    for (const guildId of GuildStore.getGuildIds()) {
        for (const parent of Object.values(ActiveJoinedThreadsStore.getActiveJoinedUnreadThreadsForGuild(guildId))) {
            for (const { channel } of Object.values(parent)) {
                if (!includeMuted && JoinedThreadsStore.isMuted(channel.id)) continue;
                const last = ReadStateStore.lastMessageId(channel.id);
                rows.push({ id: channel.id, last: last ? SnowflakeUtils.extractTimestamp(last) : 0, mentions: ReadStateStore.getMentionCount(channel.id) });
            }
        }
    }
    return rows.sort((a, b) => b.mentions - a.mentions || b.last - a.last).map(r => `${r.id}:${r.mentions}`);
}

function useUnread() {
    settings.use(["includeMuted"]);
    return useStateFromStores([ActiveJoinedThreadsStore, JoinedThreadsStore, ReadStateStore, GuildStore], unreadThreadIds, [], (a, b) => a.join() === b.join());
}

function Row({ entry, onOpen }: { entry: string; onOpen(): void; }) {
    const [id, mentions] = entry.split(":");
    const thread = ChannelStore.getChannel(id);
    if (!thread) return null;
    const parent = ChannelStore.getChannel(thread.parent_id);
    const guild = GuildStore.getGuild(thread.guild_id);

    return (
        <Clickable className={cl("row")} onClick={onOpen}>
            <div className={cl("body")}>
                <div className={cl("name")}>{thread.name}</div>
                <div className={cl("where")}>{guild?.name ?? "Unknown server"}{parent ? ` › #${parent.name}` : ""}</div>
            </div>
            {mentions !== "0" && <span className={cl("mentions")}>{mentions}</span>}
        </Clickable>
    );
}

function ThreadsModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const unread = useUnread();

    return (
        <Modal
            {...modalProps}
            size="md"
            title="Unread Threads"
            subtitle="Threads you joined that have new messages, mentions first."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            {unread.length
                ? <div className={cl("list")}>{unread.map(entry => (
                    <Row key={entry} entry={entry} onOpen={() => { modalProps.onClose(); ChannelRouter.transitionToChannel(entry.split(":")[0]); }} />
                ))}</div>
                : <Paragraph className={cl("empty")}>You're all caught up on your threads.</Paragraph>}
        </Modal>
    );
}

function ThreadIcon({ width, height }: { width?: number; height?: number; }) {
    const count = useUnread().length;

    return (
        <svg width={width} height={height} viewBox="0 0 24 24" fill="currentColor">
            <path d="M12 2.8a9.2 9.2 0 0 0-8.1 13.5l-1.5 3.8a1 1 0 0 0 1.3 1.3l3.8-1.5A9.2 9.2 0 1 0 12 2.8ZM8 11a1.2 1.2 0 1 1 0 2.4A1.2 1.2 0 0 1 8 11Zm4 0a1.2 1.2 0 1 1 0 2.4 1.2 1.2 0 0 1 0-2.4Zm4 0a1.2 1.2 0 1 1 0 2.4 1.2 1.2 0 0 1 0-2.4Z" />
            {count > 0 && <circle className={cl("dot")} cx="20" cy="4" r="4" />}
        </svg>
    );
}

function ThreadsButton() {
    const count = useUnread().length;
    return <HeaderBarButton icon={ThreadIcon} tooltip={count ? `Unread Threads (${count})` : "Unread Threads"} onClick={() => openModal(props => <ThreadsModal modalProps={props} />)} />;
}

export default definePlugin({
    name: "UnreadThreads",
    description: "Lists every thread you joined that has unread messages, across all servers, behind a button in the top bar.",
    tags: ["Servers", "Utility"],
    authors: [Devs.K3],
    settings,

    headerBarButton: {
        icon: ThreadIcon,
        render: ThreadsButton
    }
});
