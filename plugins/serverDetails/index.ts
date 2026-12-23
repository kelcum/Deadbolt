import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import { GuildStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "ServerDetails",
    description: "Show a compact read-only summary of the current server and cached role count.",
    authors: [DeadboltDevs.Zot],
    tags: ["Servers", "Utility"],
    commands: [{
        name: "dbserverdetails",
        description: "Show current server information from the local cache.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        execute(_opts, ctx) {
            const guildId = ctx.channel.guild_id;
            const guild = guildId && GuildStore.getGuild(guildId);
            if (!guild) {
                sendBotMessage(ctx.channel.id, { content: "Open a server channel first." });
                return;
            }
            const created = /^\d{17,20}$/.test(guildId) ? Number((BigInt(guildId) >> 22n) + 1420070400000n) : 0;
            const lines = ["Server: " + guild.name, "ID: " + guildId, "Cached roles: " + guild.roles.length];
            if (created) lines.push("Created: <t:" + Math.floor(created / 1000) + ":D>");
            sendBotMessage(ctx.channel.id, { content: lines.join("\n") });
        }
    }],
});
