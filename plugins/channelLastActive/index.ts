import { ChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openChannel } from "@utils/native";
import { formatDateTime, fromNow } from "@utils/text";
import definePlugin from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const NOT_TEXT = [2, 4, 13, 14];

const channelMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    if (!channel || NOT_TEXT.includes(channel.type)) return;
    const last = channel.last_message_id;
    const at = last ? timestampFromSnowflake(last) : 0;
    children.push({
        id: "vc-channellastactive",
        label: last ? `Last message ${fromNow(at)} (${formatDateTime(at)})` : "No messages yet",
        disabled: !last,
        onClick: () => { openChannel?.(channel.id, channel.guild_id, last); },
    });
};

definePlugin({
    name: "ChannelLastActive",
    description: "Right click a channel to see when its last message was sent and jump straight to it.",
    tags: ["Servers", "Utility"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        "channel-context": channelMenu,
        "thread-context": channelMenu,
        "gdm-context": channelMenu,
    },
});
