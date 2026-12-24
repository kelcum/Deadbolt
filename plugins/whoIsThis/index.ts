import * as DataStore from "@api/DataStore";
import { ChannelStore, GuildStore, MessageStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { formatDay, fromNow } from "@utils/text";
import definePlugin from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const STORE_KEY = "WhoIsThis_firstSeen";

let seen: Record<string, [at: number, channelId: string]> = {};
let dirty = false;
let timer: ReturnType<typeof setInterval> | undefined;

function remember(message: Record<string, any>, channelId: string) {
    const userId = message.author?.id;
    if (!userId || message.webhook_id || userId === UserStore.getCurrentUser()?.id) return;
    const at = Date.parse(message.timestamp);
    if (Number.isNaN(at) || seen[userId]?.[0] <= at) return;
    seen[userId] = [at, channelId];
    dirty = true;
}

function save() {
    if (!dirty) return;
    dirty = false;
    DataStore.set(STORE_KEY, seen);
}

function where(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "";
    if (!channel.guild_id) return " in your DMs";
    const guild = GuildStore.getGuild(channel.guild_id);
    return ` in #${channel.name}${guild ? ` (${guild.name})` : ""}`;
}

definePlugin({
    name: "WhoIsThis",
    description: "Adds a profile section saying when and where you first saw someone talk, plus how old their account is.",
    tags: ["Friends", "Utility"],
    authors: [DeadboltDevs.K3],

    renderProfileSection: {
        render({ userId }) {
            if (UserStore.getCurrentUser()?.id === userId) return null;
            const first = seen[userId];
            const created = timestampFromSnowflake(userId);
            return {
                type: "stack",
                gap: 4,
                children: [
                    { type: "text", text: "Who Is This", size: 12, weight: 600 },
                    { type: "text", text: first ? `You first saw them ${formatDay(first[0])}${where(first[1])}.` : "You haven't seen them talk yet.", size: 14 },
                    { type: "text", text: `Account made ${fromNow(created)}, on ${formatDay(created)}.`, size: 14 },
                ],
            };
        },
        priority: 0,
    },

    gateway: {
        MESSAGE_CREATE(message: Record<string, any>) {
            remember(message, message.channel_id);
        },
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            for (const message of MessageStore.getMessages(channelId)) remember(message, channelId);
        },
    },

    async start() {
        seen = (await DataStore.get<typeof seen>(STORE_KEY)) ?? {};
        timer = setInterval(save, 30_000);
    },

    stop() {
        clearInterval(timer);
        save();
    },
});
