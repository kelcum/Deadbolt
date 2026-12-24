import { ChannelStore, SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "BetterNSFWTag",
    description: "Adds a visible age-restricted channel indicator to the channel toolbar.",
    authors: [DeadboltDevs.Zot],
    tags: ["Accessibility", "Servers"],

    headerBarButton: {
        icon: "icons/Warning.svg",
        location: "channeltoolbar",
        render() {
            const channelId = SelectedChannelStore.getChannelId();
            const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
            if (!channel?.guild_id || !(channel.nsfw || (channel.parent_id && ChannelStore.getChannel(channel.parent_id)?.nsfw))) return null;
            return { icon: "icons/Warning.svg", tooltip: "Age-restricted channel" };
        },
    },
});
