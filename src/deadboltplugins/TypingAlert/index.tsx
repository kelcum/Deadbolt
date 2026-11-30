/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import type { User } from "@vencord/discord-types";
import { ChannelStore, IconUtils, Menu, NavigationRouter, RelationshipStore, SelectedChannelStore, UserStore, WindowStore } from "@webpack/common";

const settings = definePluginSettings({
    watchedUsers: {
        type: OptionType.STRING,
        description: "User IDs to watch, separated by commas. You can also right click someone to add them.",
        default: ""
    },
    allFriends: {
        type: OptionType.BOOLEAN,
        description: "Alert when any friend starts typing to you in a DM.",
        default: false
    },
    groups: {
        type: OptionType.BOOLEAN,
        description: "Also alert when watched people type in a group DM.",
        default: true
    },
    cooldownMinutes: {
        type: OptionType.SLIDER,
        description: "Wait this many minutes before alerting about the same chat again.",
        markers: [1, 2, 5, 10, 15, 30],
        default: 5
    }
});

const lastAlert = new Map<string, number>();

const watchedIds = () => settings.store.watchedUsers.split(/[\s,]+/).filter(Boolean);

function isWatched(userId: string) {
    return watchedIds().includes(userId) || settings.store.allFriends && RelationshipStore.isFriend(userId);
}

const userMenu: NavContextMenuPatchCallback = (children, { user }: { user?: User; }) => {
    if (!user || user.bot || user.id === UserStore.getCurrentUser().id) return;
    const ids = watchedIds();
    const watched = ids.includes(user.id);
    children.push(
        <Menu.MenuCheckboxItem
            id="vc-typing-alert-watch"
            label="Typing Alerts"
            checked={watched}
            action={() => {
                settings.store.watchedUsers = (watched ? ids.filter(id => id !== user.id) : [...ids, user.id]).join(", ");
            }}
        />
    );
};

export default definePlugin({
    name: "TypingAlert",
    description: "Notifies you when people you pick start typing to you, so you know a reply is coming.",
    tags: ["Notifications", "Friends"],
    authors: [Devs.K3],
    settings,

    contextMenus: {
        "user-context": userMenu
    },

    flux: {
        TYPING_START({ channelId, userId }: { channelId: string; userId: string; }) {
            if (userId === UserStore.getCurrentUser().id || !isWatched(userId)) return;
            const channel = ChannelStore.getChannel(channelId);
            if (!channel || !(channel.isDM() || settings.store.groups && channel.isGroupDM())) return;
            if (WindowStore.isFocused() && SelectedChannelStore.getChannelId() === channelId) return;

            const last = lastAlert.get(channelId) ?? 0;
            if (Date.now() - last < settings.store.cooldownMinutes * 60_000) return;
            lastAlert.set(channelId, Date.now());

            const user = UserStore.getUser(userId);
            const name = RelationshipStore.getNickname(userId) ?? user?.globalName ?? user?.username ?? "Someone";
            showNotification({
                title: name,
                body: channel.isGroupDM() ? `Is typing in ${channel.name || "your group DM"}…` : "Is typing to you…",
                icon: user ? IconUtils.getUserAvatarURL(user, false, 128) : undefined,
                onClick: () => NavigationRouter.transitionTo(`/channels/@me/${channelId}`)
            });
        },
        MESSAGE_CREATE({ channelId, message }: { channelId: string; message: { author: { id: string; }; }; }) {
            if (message.author.id === UserStore.getCurrentUser().id) lastAlert.delete(channelId);
        }
    },

    stop() {
        lastAlert.clear();
    }
});
