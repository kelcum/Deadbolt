import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { PresenceStore, RelationshipStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "BetterFriendList",
    description: "Search and filter friends by name and visible status with /dbfriendsearch.",
    authors: [DeadboltDevs.Zot],
    tags: ["Friends", "Utility"],
    commands: [{
        name: "dbfriendsearch",
        description: "Find friends by username, display name or status.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [
            { name: "query", description: "Username or display name.", type: ApplicationCommandOptionType.STRING },
            { name: "status", description: "Filter by visible status.", type: ApplicationCommandOptionType.STRING, choices: [{ name: "all", label: "all", value: "all" }, { name: "online", label: "online", value: "online" }, { name: "idle", label: "idle", value: "idle" }, { name: "dnd", label: "dnd", value: "dnd" }, { name: "offline", label: "offline", value: "offline" }] },
        ],
        execute(opts, ctx) {
            const query = findOption(opts, "query", "").trim().toLowerCase();
            const filter = findOption(opts, "status", "all");
            const matches = RelationshipStore.getFriends().flatMap(friend => {
                const user = UserStore.getUser(String(friend.id)) ?? friend.user;
                if (!user) return [];
                const name = user.global_name ?? user.username;
                const status = PresenceStore.getPresence(user.id)?.status ?? "offline";
                if (filter !== "all" && filter !== status) return [];
                if (!name.toLowerCase().includes(query) && !user.username.toLowerCase().includes(query)) return [];
                return [{ name, username: user.username, status }];
            }).sort((a, b) => a.name.localeCompare(b.name));
            const lines = matches.slice(0, 15).map(friend => friend.name.slice(0, 40) + " (@" + friend.username.slice(0, 40) + ") · " + friend.status);
            sendBotMessage(ctx.channel.id, { content: matches.length ? lines.join("\n") + "\nShowing " + lines.length + " of " + matches.length + " matches." : "No matching friends in your current cache." });
        }
    }],
});
