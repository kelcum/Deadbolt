import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const MB = 1024 * 1024;

let premiumType: number | undefined;

function update(guildId?: string | null) {
    const premium = premiumType ?? UserStore.getCurrentUser()?.premium_type;
    const tier = guildId ? GuildStore.getGuild(guildId)?.premium_tier : 0;
    const own = premium === 2 ? 500 : premium === 1 || premium === 3 ? 50 : 10;
    const server = tier === 3 ? 100 : tier === 2 ? 50 : 10;
    equicord.native.setImageUploadLimit?.(premium === undefined ? 0 : Math.max(own, server) * MB);
}

function currentGuild() {
    const channelId = SelectedChannelStore.getChannelId();
    return channelId ? ChannelStore.getChannel(channelId)?.guild_id : null;
}

definePlugin({
    name: "ImageAutoCompress",
    description: "Shrinks images that are over your upload limit so they still send instead of failing.",
    tags: ["Media", "Utility"],
    authors: [DeadboltDevs.K3],
    settings: definePluginSettings({
        showToast: {
            type: OptionType.BOOLEAN,
            description: "Show a short message when an image gets shrunk.",
            default: true,
        },
    }),

    gateway: {
        READY(data: { user?: { premium_type?: number; }; }) {
            premiumType = data.user?.premium_type ?? premiumType;
            update(currentGuild());
        },
        USER_UPDATE(data: { id?: string; premium_type?: number; }) {
            if (data.id !== UserStore.getCurrentUser()?.id) return;
            premiumType = data.premium_type ?? premiumType;
            update(currentGuild());
        },
        "equicord:channel-select"({ guildId }: { guildId: string | null; }) {
            update(guildId);
        },
    },

    start() {
        if (!equicord.native.setImageUploadLimit)
            showToast?.("ImageAutoCompress can't reach uploads on this Discord version, so images upload as they are.", "critical");
        update(currentGuild());
    },

    stop() {
        premiumType = undefined;
        equicord.native.setImageUploadLimit?.(0);
    },
});
