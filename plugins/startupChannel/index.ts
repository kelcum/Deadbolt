import { definePluginSettings } from "@api/Settings";
import { ChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DM = 1;

const settings = definePluginSettings({
    channelId: {
        type: OptionType.STRING,
        description: "ID of the channel to open when Discord starts. Right click a channel and pick Open On Startup to set it.",
        default: "",
    },
});

let opened = false;

const channelMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    if (!channelId) return;
    const checked = settings.store.channelId === channelId;
    children.push({
        id: "deadbolt-startup-channel",
        label: "Open On Startup",
        checked,
        onClick: () => settings.store.channelId = checked ? "" : channelId,
    });
};

definePlugin({
    name: "StartupChannel",
    description: "Opens a channel of your choice every time Discord starts.",
    tags: ["Shortcuts", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "channel-context": channelMenu,
        "thread-context": channelMenu,
        "gdm-context": channelMenu,
        "user-context"(children, context) {
            if (context.channelId && ChannelStore.getChannel(context.channelId)?.type === DM) channelMenu(children, context);
        },
    },

    gateway: {
        READY() {
            const { channelId } = settings.store;
            const channel = channelId && ChannelStore.getChannel(channelId);
            if (opened || !channel) return;
            opened = true;
            openChannel?.(channelId, channel.guild_id);
        },
    },
});
