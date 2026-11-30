/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ChatBarButton, ChatBarButtonFactory } from "@api/ChatButtons";
import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Devs } from "@utils/constants";
import { getUniqueUsername } from "@utils/discord";
import { proxyLazy } from "@utils/lazy";
import definePlugin from "@utils/types";
import type { Message, User } from "@vencord/discord-types";
import { Menu, SelectedChannelStore, UserStore, zustandCreate } from "@webpack/common";

type Filter = { channelId: string; userId: string; } | null;

interface FilterStore {
    <T>(selector: (state: { filter: Filter; }) => T): T;
    getState(): { filter: Filter; };
    setState(state: { filter: Filter; }): void;
}

const useFilter: FilterStore = proxyLazy(() => zustandCreate(() => ({ filter: null })));

const AUTHOR = "data-vc-userfilter-author";
const CHANNEL = "data-vc-userfilter-channel";

let style: HTMLStyleElement | undefined;

function setFilter(filter: Filter) {
    useFilter.setState({ filter });
    style ??= document.head.appendChild(document.createElement("style"));
    style.textContent = filter ? `[${CHANNEL}="${filter.channelId}"]:not([${AUTHOR}="${filter.userId}"]){display:none}` : "";
}

function FilterIcon({ width = 20, height = 20 }: { width?: number | string; height?: number | string; }) {
    return (
        <svg width={width} height={height} viewBox="0 0 24 24" fill="currentColor">
            <path d="M3 5a1 1 0 0 1 1-1h16a1 1 0 0 1 .8 1.6L15 13.3V19a1 1 0 0 1-.55.9l-4 2A1 1 0 0 1 9 21v-7.7L3.2 5.6A1 1 0 0 1 3 5Z" />
        </svg>
    );
}

const FilterButton: ChatBarButtonFactory = ({ isMainChat, channel }) => {
    const userId = useFilter(s => s.filter?.channelId === channel.id ? s.filter.userId : null);
    if (!isMainChat || !userId) return null;
    const user = UserStore.getUser(userId);

    return (
        <ChatBarButton tooltip={`Showing only ${user ? getUniqueUsername(user) : "one person"}. Click to show everyone.`} onClick={() => setFilter(null)}>
            <FilterIcon />
        </ChatBarButton>
    );
};

const patchUserMenu: NavContextMenuPatchCallback = (children, { user }: { user?: User; }) => {
    const channelId = SelectedChannelStore.getChannelId();
    if (!user || !channelId) return;
    const { filter } = useFilter.getState();
    const active = filter?.channelId === channelId && filter.userId === user.id;

    children.push(
        <Menu.MenuItem
            id="vc-userfilter"
            label={active ? "Show Everyone's Messages" : "Show Only Their Messages"}
            action={() => setFilter(active ? null : { channelId, userId: user.id })}
        />
    );
};

export default definePlugin({
    name: "UserFilter",
    description: "Right click someone to show only their messages in the open channel. Click the filter button in the chat bar to show everyone again.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],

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
        "user-context": patchUserMenu
    },

    chatBarButton: {
        icon: FilterIcon,
        render: FilterButton
    },

    messageProps(message: Message) {
        return { [AUTHOR]: message.author.id, [CHANNEL]: message.channel_id };
    },

    stop() {
        useFilter.setState({ filter: null });
        style?.remove();
        style = undefined;
    }
});
