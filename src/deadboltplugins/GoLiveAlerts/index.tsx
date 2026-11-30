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
import { ChannelStore, GuildStore, IconUtils, Menu, NavigationRouter, RelationshipStore, SelectedChannelStore, UserStore, VoiceStateStore } from "@webpack/common";

interface VoiceUpdate {
    userId: string;
    channelId?: string | null;
    guildId?: string | null;
    selfStream?: boolean;
}

const COOLDOWN = 10 * 60_000;

const settings = definePluginSettings({
    allFriends: {
        type: OptionType.BOOLEAN,
        description: "Alert when any friend goes live.",
        default: true
    },
    watchedUsers: {
        type: OptionType.STRING,
        description: "More user IDs to watch, separated by commas. You can also right click someone to add them.",
        default: ""
    },
    ignoreOwnChannel: {
        type: OptionType.BOOLEAN,
        description: "Skip people going live in the voice channel you're already in.",
        default: true
    }
});

const streaming = new Set<string>();
const lastAlert = new Map<string, number>();

const watchedIds = () => settings.store.watchedUsers.split(/[\s,]+/).filter(Boolean);

function isWatched(userId: string) {
    return watchedIds().includes(userId) || settings.store.allFriends && RelationshipStore.isFriend(userId);
}

function alert(userId: string, channelId: string) {
    const last = lastAlert.get(userId) ?? 0;
    if (Date.now() - last < COOLDOWN) return;
    lastAlert.set(userId, Date.now());

    const channel = ChannelStore.getChannel(channelId);
    const guild = channel?.guild_id ? GuildStore.getGuild(channel.guild_id) : null;
    const user = UserStore.getUser(userId);
    const name = RelationshipStore.getNickname(userId) ?? user?.globalName ?? user?.username ?? "Someone";
    const place = channel ? (guild ? `${channel.name} in ${guild.name}` : channel.name || "a call") : "a voice channel";

    showNotification({
        title: `${name} went live`,
        body: `Streaming in ${place}.`,
        icon: user ? IconUtils.getUserAvatarURL(user, false, 128) : undefined,
        onClick: () => NavigationRouter.transitionTo(`/channels/${channel?.guild_id ?? "@me"}/${channelId}`)
    });
}

const userMenu: NavContextMenuPatchCallback = (children, { user }: { user?: User; }) => {
    if (!user || user.bot || user.id === UserStore.getCurrentUser().id) return;
    const ids = watchedIds();
    const watched = ids.includes(user.id);
    children.push(
        <Menu.MenuCheckboxItem
            id="vc-golive-alerts-watch"
            label="Go Live Alerts"
            checked={watched}
            action={() => {
                settings.store.watchedUsers = (watched ? ids.filter(id => id !== user.id) : [...ids, user.id]).join(", ");
            }}
        />
    );
};

export default definePlugin({
    name: "GoLiveAlerts",
    description: "Notifies you when friends or people you pick start streaming in a voice channel you can see.",
    tags: ["Notifications", "Friends", "Voice"],
    authors: [Devs.K3],
    settings,

    contextMenus: {
        "user-context": userMenu
    },

    flux: {
        VOICE_STATE_UPDATES({ voiceStates }: { voiceStates: VoiceUpdate[]; }) {
            const me = UserStore.getCurrentUser().id;
            for (const { userId, channelId, selfStream } of voiceStates) {
                const live = !!(selfStream && channelId);
                if (!live) {
                    streaming.delete(userId);
                    continue;
                }
                if (streaming.has(userId)) continue;
                streaming.add(userId);
                if (userId === me || !isWatched(userId)) continue;
                if (settings.store.ignoreOwnChannel && SelectedChannelStore.getVoiceChannelId() === channelId) continue;
                alert(userId, channelId);
            }
        }
    },

    start() {
        for (const states of Object.values(VoiceStateStore.getAllVoiceStates())) {
            for (const state of Object.values(states)) if (state.selfStream && state.channelId) streaming.add(state.userId);
        }
    },

    stop() {
        streaming.clear();
        lastAlert.clear();
    }
});
