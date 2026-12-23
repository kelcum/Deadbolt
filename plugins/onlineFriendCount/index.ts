import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import { PresenceStore, RelationshipStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "OnlineFriendCount",
    description: "Show the number of friends with visible online, idle or do not disturb status.",
    authors: [DeadboltDevs.Zot],
    tags: ["Friends", "Utility"],
    commands: [{
        name: "dbfriends",
        description: "Show friend counts by visible status.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        execute(_opts, ctx) {
            const friends = RelationshipStore.getFriends();
            const statuses = friends.map(friend => PresenceStore.getPresence(String(friend.id))?.status);
            const online = statuses.filter(status => status === "online").length;
            const idle = statuses.filter(status => status === "idle").length;
            const dnd = statuses.filter(status => status === "dnd").length;
            sendBotMessage(ctx.channel.id, {
                content: "Friends: " + friends.length + "\nOnline: " + online + "\nIdle: " + idle + "\nDo not disturb: " + dnd + "\nOffline or unknown: " + (friends.length - online - idle - dnd),
            });
        }
    }],
});
