/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { Channel } from "@vencord/discord-types";
import { Menu, MessageActions, moment, ReadStateStore, SnowflakeUtils } from "@webpack/common";

const channelMenu: NavContextMenuPatchCallback = (children, { channel }: { channel?: Channel; }) => {
    if (!channel || channel.isCategory() || channel.isGuildVocal()) return;
    const last = channel.lastMessageId ?? ReadStateStore.lastMessageId(channel.id);
    const at = last ? SnowflakeUtils.extractTimestamp(last) : 0;
    children.push(
        <Menu.MenuItem
            id="vc-channellastactive"
            label={last ? `Last message ${moment(at).fromNow()}` : "No messages yet"}
            subtext={last ? moment(at).format("LLL") : undefined}
            disabled={!last}
            action={() => last && MessageActions.jumpToMessage({ channelId: channel.id, messageId: last, flash: true, jumpType: "INSTANT" })}
        />
    );
};

export default definePlugin({
    name: "ChannelLastActive",
    description: "Right click a channel to see when its last message was sent and jump straight to it.",
    tags: ["Servers", "Utility"],
    authors: [Devs.K3],

    contextMenus: {
        "channel-context": channelMenu,
        "thread-context": channelMenu,
        "gdm-context": channelMenu
    }
});
