/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { Channel } from "@vencord/discord-types";
import { ChannelRouter, ChannelStore, Menu } from "@webpack/common";

const settings = definePluginSettings({
    channelId: {
        type: OptionType.STRING,
        description: "ID of the channel to open when Discord starts. Right click a channel and pick Open On Startup to set it.",
        default: ""
    }
});

let opened = false;

const channelMenu: NavContextMenuPatchCallback = (children, { channel }: { channel?: Channel; }) => {
    if (!channel) return;
    const checked = settings.store.channelId === channel.id;
    children.push(
        <Menu.MenuCheckboxItem
            id="vc-startupchannel"
            label="Open On Startup"
            checked={checked}
            action={() => settings.store.channelId = checked ? "" : channel.id}
        />
    );
};

export default definePlugin({
    name: "StartupChannel",
    description: "Opens a channel of your choice every time Discord starts.",
    tags: ["Shortcuts", "Utility"],
    authors: [Devs.K3],
    settings,

    contextMenus: {
        "channel-context": channelMenu,
        "thread-context": channelMenu,
        "gdm-context": channelMenu,
        "user-context": (children, { channel }: { channel?: Channel; }) => {
            if (channel?.isDM()) channelMenu(children, { channel });
        }
    },

    flux: {
        CONNECTION_OPEN() {
            const { channelId } = settings.store;
            if (opened || !channelId) return;
            opened = true;
            if (ChannelStore.getChannel(channelId)) ChannelRouter.transitionToChannel(channelId);
        }
    }
});
