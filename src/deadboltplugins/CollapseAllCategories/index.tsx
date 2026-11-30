/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import type { Channel } from "@vencord/discord-types";
import { FluxDispatcher, Menu } from "@webpack/common";

const patchChannelMenu: NavContextMenuPatchCallback = (children, { channel }: { channel?: Channel; }) => {
    if (!channel?.isCategory()) return;
    children.push(
        <Menu.MenuGroup>
            <Menu.MenuItem
                id="vc-expand-all-categories"
                label="Expand All Categories"
                action={() => FluxDispatcher.dispatch({ type: "CATEGORY_EXPAND_ALL", guildId: channel.guild_id })}
            />
        </Menu.MenuGroup>
    );
};

export default definePlugin({
    name: "CollapseAllCategories",
    description: "Adds Expand All Categories to the category right click menu, next to Discord's own Collapse All Categories.",
    tags: ["Servers", "Organisation"],
    authors: [Devs.K3],

    contextMenus: {
        "channel-context": patchChannelMenu
    }
});
