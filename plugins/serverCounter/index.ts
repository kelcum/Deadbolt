import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import { GuildStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "ServerCounter",
    description: "Show the number of joined servers with /dbservers.",
    authors: [DeadboltDevs.Zot],
    tags: ["Servers", "Utility"],
    commands: [{
        name: "dbservers",
        description: "Show the number of joined servers.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        execute(_opts, ctx) {
            sendBotMessage(ctx.channel.id, { content: "Joined servers: " + GuildStore.getGuilds().length });
        }
    }],
});
