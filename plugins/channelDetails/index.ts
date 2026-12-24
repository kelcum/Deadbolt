import { ChannelStore, GuildStore, PermissionStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

function openDetails(channel: Record<string, any>) {
    const guild = channel.guild_id ? GuildStore.getGuild(channel.guild_id) : undefined;
    const rows: [string, string][] = [
        ["Name", channel.name || "Direct message"],
        ["Channel ID", channel.id],
        ["Created", formatDateTime(timestampFromSnowflake(channel.id))],
    ];
    if (guild) rows.push(["Server", guild.name], ["Age restricted", channel.nsfw ? "Yes" : "No"]);
    if (guild && channel.topic) rows.push(["Topic", channel.topic]);

    const modal = openModal({
        title: "Channel details",
        size: "md",
        body: {
            type: "stack",
            gap: 12,
            children: rows.map(([name, value]) => ({
                type: "stack",
                gap: 4,
                children: [{ type: "text", text: name, size: 12, color: "muted" }, { type: "text", text: value, size: 14 }],
            })),
        },
        footer: [
            { label: "Copy details", action: "copy", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            if (action === "close") {
                modal.close();
                return;
            }
            copyToClipboard?.(rows.map(([name, value]) => `${name}: ${value}`).join("\n"));
            showToast?.("Copied.", "success");
        },
    });
}

const channelMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    if (!channel || (channel.guild_id && !PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel))) return;
    children.push({ id: "db-channel-details", label: "Channel details", onClick: () => openDetails(channel) });
};

definePlugin({
    name: "ChannelDetails",
    description: "Right-click a channel to see its ID, creation date and topic.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility", "Servers"],
    contextMenus: { "channel-context": channelMenu, "thread-context": channelMenu, "gdm-context": channelMenu },
});
