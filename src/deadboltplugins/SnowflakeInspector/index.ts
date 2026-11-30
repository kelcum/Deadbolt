/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { ChannelStore, GuildRoleStore, GuildStore, MessageStore, SnowflakeUtils, UserStore } from "@webpack/common";

function whatIs(id: string, channelId: string) {
    const user = UserStore.getUser(id);
    if (user) return `the ${user.bot ? "bot" : "user"} **${user.username}** (<@${id}>)`;
    const guild = GuildStore.getGuild(id);
    if (guild) return `the server **${guild.name}**`;
    const channel = ChannelStore.getChannel(id);
    if (channel) return channel.guild_id ? `the channel <#${id}>` : "one of your DMs";
    for (const g of Object.values(GuildStore.getGuilds())) {
        const role = GuildRoleStore.getRole(g.id, id);
        if (role) return `the role **${role.name}** in ${g.name}`;
    }
    if (MessageStore.getMessage(channelId, id)) return "a message in this channel";
    return "nothing Discord has loaded right now, so it could be a message, emoji, sticker or something you can't see";
}

export default definePlugin({
    name: "SnowflakeInspector",
    description: "Adds /snowflake, which tells you when any Discord ID was created and what it belongs to, if Discord has it loaded.",
    tags: ["Commands", "Developers"],
    authors: [Devs.K3],

    commands: [
        {
            name: "snowflake",
            description: "See when a Discord ID was created and what it belongs to.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                {
                    name: "id",
                    description: "Any Discord ID, mention or link.",
                    type: ApplicationCommandOptionType.STRING,
                    required: true
                }
            ],
            execute: (opts, ctx) => {
                const ids = findOption(opts, "id", "").match(/\d{17,20}/g) ?? [];
                if (!ids.length) {
                    sendBotMessage(ctx.channel.id, { content: "That doesn't look like a Discord ID. IDs are 17 to 20 digits long." });
                    return;
                }
                const lines = ids.slice(0, 5).map(id => {
                    const created = Math.floor(SnowflakeUtils.extractTimestamp(id) / 1000);
                    const worker = Number(BigInt(id) >> 17n & 31n);
                    const increment = Number(BigInt(id) & 4095n);
                    return `\`${id}\` was created <t:${created}:F> (<t:${created}:R>). It's ${whatIs(id, ctx.channel.id)}. Worker ${worker}, increment ${increment}.`;
                });
                sendBotMessage(ctx.channel.id, { content: lines.join("\n") });
            }
        }
    ]
});
