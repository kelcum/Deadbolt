/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Vendicated and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { Channel, Guild } from "@vencord/discord-types";
import { FluxDispatcher, Menu, ReadStateStore } from "@webpack/common";

const settings = definePluginSettings({}).withPrivateSettings<{
    guilds?: string[];
}>();

let active = new Set<string>();

function toggle(guildId: string) {
    if (!active.delete(guildId)) active.add(guildId);
    settings.store.guilds = [...active];
    FluxDispatcher.dispatch({ type: "GUILD_MUTE_EXPIRED", guildId });
}

const guildMenu: NavContextMenuPatchCallback = (children, { guild }: { guild?: Guild; }) => {
    if (!guild) return;
    const item = (
        <Menu.MenuCheckboxItem
            id="vc-unread-channels-only"
            label="Show Unread Channels Only"
            checked={active.has(guild.id)}
            action={() => toggle(guild.id)}
        />
    );
    const group = findGroupChildrenByChildId("hide-muted-channels", children);
    if (group) group.splice(group.findIndex(c => c?.props?.id === "hide-muted-channels") + 1, 0, item);
    else children.push(<Menu.MenuGroup>{item}</Menu.MenuGroup>);
};

export default definePlugin({
    name: "UnreadChannelsOnly",
    description: "Adds Show Unread Channels Only to a server's menu, which hides every channel without new messages in that server until you turn it off.",
    tags: ["Servers", "Organisation"],
    authors: [Devs.K3],
    settings,

    patches: [
        {
            find: '"placeholder-channel-id"',
            replacement: {
                match: /(?=(\i)\.hideMutedChannels&&\1\.mutedChannelIds\.has\(this\.id\)\?\{renderLevel:2,threadIds:(\i)\})/,
                replace: "$self.isHidden(this.record)?{renderLevel:2,threadIds:$2}:"
            }
        }
    ],

    contextMenus: {
        "guild-header-popout": guildMenu,
        "guild-context": guildMenu
    },

    isHidden(channel: Channel) {
        return active.has(channel.guild_id) && !ReadStateStore.hasUnread(channel.id);
    },

    start() {
        active = new Set(settings.store.guilds);
    }
});
