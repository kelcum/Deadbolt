/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ChatBarButton, ChatBarButtonFactory } from "@api/ChatButtons";
import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Devs } from "@utils/constants";
import { proxyLazy } from "@utils/lazy";
import definePlugin from "@utils/types";
import type { Message } from "@vencord/discord-types";
import { ChannelStore, FluxDispatcher, Menu, MessageStore, PendingReplyStore, PermissionsBits, PermissionStore, zustandCreate } from "@webpack/common";

interface Sticky {
    messageId: string;
    shouldMention: boolean;
}

interface StickyState {
    sticky: Record<string, Sticky>;
}

interface StickyStore {
    <T>(selector: (state: StickyState) => T): T;
    getState(): StickyState;
    setState(state: StickyState): void;
}

const useSticky: StickyStore = proxyLazy(() => zustandCreate(() => ({ sticky: {} })));
const sending = new Set<string>();

function setSticky(channelId: string, value: Sticky | null) {
    const sticky = { ...useSticky.getState().sticky };
    if (value) sticky[channelId] = value;
    else delete sticky[channelId];
    useSticky.setState({ sticky });
}

function reply(channelId: string, message: Message, shouldMention: boolean) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return;
    FluxDispatcher.dispatch({
        type: "CREATE_PENDING_REPLY",
        channel,
        message,
        shouldMention,
        showMentionToggle: !channel.isPrivate()
    });
}

function startSticky(message: Message) {
    const channelId = message.channel_id;
    const shouldMention = PendingReplyStore.getPendingReply(channelId)?.shouldMention ?? true;
    setSticky(channelId, { messageId: message.id, shouldMention });
    reply(channelId, message, shouldMention);
}

function PinIcon({ width = 20, height = 20 }: { width?: number | string; height?: number | string; }) {
    return (
        <svg width={width} height={height} viewBox="0 0 24 24" fill="currentColor">
            <path d="M10 4.5 4 9.5l6 5V11c4.5 0 7.6 1.5 10 5-1-5-4-9.5-10-10V4.5Z" />
            <path d="M3 20h18v2H3z" />
        </svg>
    );
}

const StickyButton: ChatBarButtonFactory = ({ isMainChat, channel }) => {
    const active = useSticky(s => !!s.sticky[channel.id]);
    if (!isMainChat || !active) return null;
    return (
        <ChatBarButton tooltip="Sticky reply is on. Click to stop replying to this message." onClick={() => setSticky(channel.id, null)}>
            <PinIcon />
        </ChatBarButton>
    );
};

const messageMenu: NavContextMenuPatchCallback = (children, { message }: { message?: Message; }) => {
    if (!message?.id) return;
    const channel = ChannelStore.getChannel(message.channel_id);
    if (!channel || channel.guild_id && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)) return;
    const active = useSticky.getState().sticky[channel.id]?.messageId === message.id;

    children.push(
        <Menu.MenuItem
            id="vc-sticky-reply"
            label={active ? "Stop Sticky Reply" : "Sticky Reply"}
            action={() => active ? setSticky(channel.id, null) : startSticky(message)}
        />
    );
};

export default definePlugin({
    name: "StickyReply",
    description: "Right click a message and pick Sticky Reply to keep replying to it with every message you send, until you close the reply or click the chat bar button.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],

    contextMenus: {
        "message": messageMenu
    },

    chatBarButton: {
        icon: PinIcon,
        render: StickyButton
    },

    onBeforeMessageSend(channelId) {
        if (useSticky.getState().sticky[channelId]) sending.add(channelId);
    },

    flux: {
        DELETE_PENDING_REPLY({ channelId }: { channelId: string; }) {
            const sticky = useSticky.getState().sticky[channelId];
            if (!sticky) return;
            if (!sending.delete(channelId)) {
                setSticky(channelId, null);
                return;
            }
            const message = MessageStore.getMessage(channelId, sticky.messageId);
            if (!message) {
                setSticky(channelId, null);
                return;
            }
            setTimeout(() => reply(channelId, message, sticky.shouldMention), 0);
        },
        CREATE_PENDING_REPLY({ channel, message }: { channel: { id: string; }; message: Message; }) {
            const sticky = useSticky.getState().sticky[channel.id];
            if (sticky && sticky.messageId !== message.id) setSticky(channel.id, null);
        },
        SET_PENDING_REPLY_SHOULD_MENTION({ channelId, shouldMention }: { channelId: string; shouldMention: boolean; }) {
            const sticky = useSticky.getState().sticky[channelId];
            if (sticky) setSticky(channelId, { ...sticky, shouldMention });
        },
        MESSAGE_DELETE({ channelId, id }: { channelId: string; id: string; }) {
            if (useSticky.getState().sticky[channelId]?.messageId === id) setSticky(channelId, null);
        }
    },

    stop() {
        sending.clear();
        useSticky.setState({ sticky: {} });
    }
});
