/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { GuildReadStateStore, Menu, SelectedGuildStore, useStateFromStores } from "@webpack/common";

interface GuildNode {
    type: "guild" | "folder";
    id: number | string;
    children: GuildNode[];
}

const KEYS: "enabled"[] = ["enabled"];

const settings = definePluginSettings({
    enabled: {
        type: OptionType.BOOLEAN,
        description: "Only show servers with unread messages or mentions. You can also toggle this by right clicking any server.",
        default: false
    }
});

const showsUp = (id: string, selected: string | null) => id === selected || GuildReadStateStore.hasUnread(id) || GuildReadStateStore.getMentionCount(id) > 0;

const patchGuildMenu: NavContextMenuPatchCallback = children => {
    children.push(
        <Menu.MenuGroup>
            <Menu.MenuCheckboxItem
                id="vc-unreadserversonly"
                label="Only Show Unread Servers"
                checked={settings.store.enabled}
                action={() => settings.store.enabled = !settings.store.enabled}
            />
        </Menu.MenuGroup>
    );
};

export default definePlugin({
    name: "UnreadServersOnly",
    description: "Adds a toggle to the server right click menu that hides every server without unread messages from the server list.",
    tags: ["Servers", "Organisation"],
    authors: [Devs.K3],
    settings,

    patches: [
        {
            find: '("guildsnav")',
            replacement: {
                match: /(\i)(\.map\(.{0,30}\}\),\i)/,
                replace: "$self.useUnreadGuilds($1)$2"
            }
        }
    ],

    contextMenus: {
        "guild-context": patchGuildMenu
    },

    useUnreadGuilds(guilds: GuildNode[]) {
        const { enabled } = settings.use(KEYS);
        const visible = useStateFromStores([GuildReadStateStore, SelectedGuildStore], () => {
            if (!enabled) return null;
            const selected = SelectedGuildStore.getGuildId();
            const ids = guilds.flatMap(g => g.type === "folder" ? g.children.map(c => String(c.id)) : [String(g.id)]);
            return ids.filter(id => showsUp(id, selected)).join();
        }, [enabled, guilds]);
        if (visible === null) return guilds;

        const keep = new Set(visible.split(","));
        return guilds.flatMap(g => {
            if (g.type === "guild") return keep.has(String(g.id)) ? [g] : [];
            const children = g.children.filter(c => keep.has(String(c.id)));
            return children.length ? [{ ...g, children }] : [];
        });
    }
});
