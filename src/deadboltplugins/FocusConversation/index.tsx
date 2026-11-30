/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ChatBarButton, ChatBarButtonFactory } from "@api/ChatButtons";
import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { getUniqueUsername } from "@utils/discord";
import { proxyLazy } from "@utils/lazy";
import { humanFriendlyJoin } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";
import type { Message, User } from "@vencord/discord-types";
import { Menu, MessageStore, SelectedChannelStore, UserStore, zustandCreate } from "@webpack/common";

type Focus = { channelId: string; userIds: string[]; } | null;

interface FocusStore {
    <T>(selector: (state: { focus: Focus; }) => T): T;
    getState(): { focus: Focus; };
    setState(state: { focus: Focus; }): void;
}

const useFocus: FocusStore = proxyLazy(() => zustandCreate(() => ({ focus: null })));

const AUTHOR = "data-vc-focusconv-author";
const CHANNEL = "data-vc-focusconv-channel";

const settings = definePluginSettings({
    opacity: {
        type: OptionType.SLIDER,
        description: "How visible other people's messages stay while focusing, in percent.",
        markers: [10, 20, 30, 40, 50, 60],
        default: 30
    }
});

let style: HTMLStyleElement | undefined;

function setFocus(focus: Focus) {
    useFocus.setState({ focus });
    style ??= document.head.appendChild(document.createElement("style"));
    if (!focus) {
        style.textContent = "";
        return;
    }
    const others = focus.userIds.map(id => `:not([${AUTHOR}="${id}"])`).join("");
    const selector = `[${CHANNEL}="${focus.channelId}"]${others}`;
    style.textContent = `${selector}{opacity:${settings.store.opacity / 100};transition:opacity .15s}${selector}:hover{opacity:1}`;
}

function focusOn(channelId: string, userIds: string[]) {
    const me = UserStore.getCurrentUser().id;
    setFocus({ channelId, userIds: [...new Set([me, ...userIds])] });
}

function names(userIds: string[]) {
    const me = UserStore.getCurrentUser().id;
    return humanFriendlyJoin(userIds.filter(id => id !== me).map(id => {
        const user = UserStore.getUser(id);
        return user ? getUniqueUsername(user) : "someone";
    }));
}

function FocusIcon({ width = 20, height = 20 }: { width?: number | string; height?: number | string; }) {
    return (
        <svg width={width} height={height} viewBox="0 0 24 24" fill="currentColor">
            <path d="M12 5C6.5 5 2.7 9.4 1.5 11.2a1.4 1.4 0 0 0 0 1.6C2.7 14.6 6.5 19 12 19s9.3-4.4 10.5-6.2a1.4 1.4 0 0 0 0-1.6C21.3 9.4 17.5 5 12 5Zm0 11a4 4 0 1 1 0-8 4 4 0 0 1 0 8Zm0-2a2 2 0 1 0 0-4 2 2 0 0 0 0 4Z" />
        </svg>
    );
}

const FocusButton: ChatBarButtonFactory = ({ isMainChat, channel }) => {
    const userIds = useFocus(s => s.focus?.channelId === channel.id ? s.focus.userIds : null);
    if (!isMainChat || !userIds) return null;
    return (
        <ChatBarButton tooltip={`Focusing on you and ${names(userIds)}. Click to show everyone normally.`} onClick={() => setFocus(null)}>
            <FocusIcon />
        </ChatBarButton>
    );
};

const messageMenu: NavContextMenuPatchCallback = (children, { message }: { message?: Message; }) => {
    if (!message?.author) return;
    const { focus } = useFocus.getState();
    const active = focus?.channelId === message.channel_id;
    const referenced = message.messageReference?.message_id && MessageStore.getMessage(message.channel_id, message.messageReference.message_id);

    children.push(
        <Menu.MenuItem
            id="vc-focusconv"
            label={active ? "Stop Focusing" : "Focus on This Conversation"}
            action={() => active ? setFocus(null) : focusOn(message.channel_id, [message.author.id, ...referenced ? [referenced.author.id] : []])}
        />
    );
};

const userMenu: NavContextMenuPatchCallback = (children, { user }: { user?: User; }) => {
    const channelId = SelectedChannelStore.getChannelId();
    if (!user || !channelId || user.id === UserStore.getCurrentUser().id) return;
    const { focus } = useFocus.getState();
    const inFocus = focus?.channelId === channelId && focus.userIds.includes(user.id);

    children.push(
        <Menu.MenuItem
            id="vc-focusconv-user"
            label={inFocus ? "Remove From Focus" : focus?.channelId === channelId ? "Add to Focus" : "Focus on Your Chat With Them"}
            action={() => {
                if (focus?.channelId !== channelId) return focusOn(channelId, [user.id]);
                const userIds = inFocus ? focus.userIds.filter(id => id !== user.id) : [...focus.userIds, user.id];
                setFocus(userIds.length > 1 ? { channelId, userIds } : null);
            }}
        />
    );
};

export default definePlugin({
    name: "FocusConversation",
    description: "Right click a message and pick Focus on This Conversation to fade out everyone except you and the people you're talking with.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],
    settings,

    patches: [
        {
            find: "Message must not be a thread starter message",
            replacement: {
                match: /"aria-setsize":-1,(?=.{0,150}?#{intl::MESSAGE_A11Y_ROLE_DESCRIPTION})/,
                replace: "...$self.messageProps(arguments[0].message),$&"
            }
        }
    ],

    contextMenus: {
        "message": messageMenu,
        "user-context": userMenu
    },

    chatBarButton: {
        icon: FocusIcon,
        render: FocusButton
    },

    messageProps(message: Message) {
        return { [AUTHOR]: message.author.id, [CHANNEL]: message.channel_id };
    },

    flux: {
        CHANNEL_SELECT({ channelId }: { channelId: string | null; }) {
            const { focus } = useFocus.getState();
            if (focus && focus.channelId !== channelId) setFocus(null);
        }
    },

    stop() {
        useFocus.setState({ focus: null });
        style?.remove();
        style = undefined;
    }
});
