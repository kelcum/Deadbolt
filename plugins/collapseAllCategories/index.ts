import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { ChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const patchCategoryMenu: NavContextMenuPatchCallback = (children, { channelId, guildId }) => {
    const id = guildId ?? (channelId && ChannelStore.getChannel(channelId)?.guild_id);
    if (!id) return;
    children.push([{
        id: "vc-expand-all-categories",
        label: "Expand All Categories",
        onClick() {
            const categories = ChannelStore.getChannels(id).filter(channel => channel.type === 4);
            RestAPI.patch({
                url: `/users/@me/guilds/${id}/settings`,
                body: { channel_overrides: Object.fromEntries(categories.map(channel => [channel.id, { collapsed: false }])) }
            }).catch(() => showToast?.("Couldn't expand the categories.", "danger"));
        }
    }]);
};

definePlugin({
    name: "CollapseAllCategories",
    description: "Adds Expand All Categories to the category right click menu, next to Discord's own Collapse All Categories.",
    tags: ["Servers", "Organisation"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        "channel-category-context": patchCategoryMenu
    }
});
