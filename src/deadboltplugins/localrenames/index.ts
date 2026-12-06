/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Vendicated and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import definePlugin from "@utils/types";
import { ChannelStore, FluxDispatcher, GuildStore } from "@webpack/common";

const STORE_KEY = "Deadbolt_LocalRenames";
const REAPPLY_MS = 10000;
const EVENTS = ["GUILD_UPDATE", "GUILD_CREATE", "CHANNEL_UPDATE", "CHANNEL_CREATE", "CONNECTION_OPEN"];

interface Names {
    guilds: Record<string, string>;
    channels: Record<string, string>;
}

let names: Names = { guilds: {}, channels: {} };
const originalGuilds = new Map<string, string>();
const originalChannels = new Map<string, string>();
let timer: ReturnType<typeof setInterval> | undefined;

const save = () => DataStore.set(STORE_KEY, names);

function apply() {
    let guildsChanged = false;
    let channelsChanged = false;

    for (const [id, custom] of Object.entries(names.guilds)) {
        const guild = GuildStore.getGuild(id);
        if (guild && guild.name !== custom) {
            originalGuilds.set(id, guild.name);
            guild.name = custom;
            guildsChanged = true;
        }
    }
    for (const [id, custom] of Object.entries(names.channels)) {
        const channel = ChannelStore.getChannel(id);
        if (channel && channel.name !== custom) {
            originalChannels.set(id, channel.name);
            channel.name = custom;
            channelsChanged = true;
        }
    }

    if (guildsChanged) GuildStore.emitChange();
    if (channelsChanged) ChannelStore.emitChange();
}

function restoreGuild(id: string) {
    const guild = GuildStore.getGuild(id);
    const original = originalGuilds.get(id);
    if (guild && original !== undefined) guild.name = original;
    originalGuilds.delete(id);
    GuildStore.emitChange();
}

function restoreChannel(id: string) {
    const channel = ChannelStore.getChannel(id);
    const original = originalChannels.get(id);
    if (channel && original !== undefined) channel.name = original;
    originalChannels.delete(id);
    ChannelStore.emitChange();
}

function onChange() {
    setTimeout(apply, 0);
}

export default definePlugin({
    name: "Local renames",
    description: "Rename servers, channels and group chats just for you, without changing anything for anyone else. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Customisation", "Organisation"],
    dependencies: ["CommandsAPI"],
    commands: [
        {
            name: "localrename",
            description: "Rename the channel or group chat you're in, only for you.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "name",
                description: "The name you want to see.",
                type: ApplicationCommandOptionType.STRING,
                required: true
            }],
            async execute(opts, ctx) {
                const name = findOption<string>(opts, "name", "").trim().slice(0, 100);
                if (!name) return sendBotMessage(ctx.channel.id, { content: "Type the name you want." });
                if (ctx.channel.isDM()) {
                    return sendBotMessage(ctx.channel.id, { content: "One-on-one chats are named after the person, so they can't be renamed here. Friend nicknames or ShowMeYourName can do that." });
                }
                names.channels[ctx.channel.id] = name;
                await save();
                apply();
                sendBotMessage(ctx.channel.id, { content: `This chat now shows as **${name}** for you.` });
            }
        },
        {
            name: "localrenameserver",
            description: "Rename the server you're in, only for you.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "name",
                description: "The name you want to see.",
                type: ApplicationCommandOptionType.STRING,
                required: true
            }],
            async execute(opts, ctx) {
                const name = findOption<string>(opts, "name", "").trim().slice(0, 100);
                if (!name) return sendBotMessage(ctx.channel.id, { content: "Type the name you want." });
                if (!ctx.guild) return sendBotMessage(ctx.channel.id, { content: "Run this inside the server you want to rename." });
                names.guilds[ctx.guild.id] = name;
                await save();
                apply();
                sendBotMessage(ctx.channel.id, { content: `This server now shows as **${name}** for you.` });
            }
        },
        {
            name: "localrenamereset",
            description: "Put the original names back for this channel and its server.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                if (names.channels[ctx.channel.id]) {
                    delete names.channels[ctx.channel.id];
                    restoreChannel(ctx.channel.id);
                }
                if (ctx.guild && names.guilds[ctx.guild.id]) {
                    delete names.guilds[ctx.guild.id];
                    restoreGuild(ctx.guild.id);
                }
                await save();
                sendBotMessage(ctx.channel.id, { content: "Original names are back." });
            }
        },
        {
            name: "localrenamelist",
            description: "Show everything you've renamed.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const lines = [
                    ...Object.entries(names.guilds).map(([id, name]) => `Server **${name}** (was ${originalGuilds.get(id) ?? "unknown"})`),
                    ...Object.entries(names.channels).map(([id, name]) => `Chat **${name}** (was ${originalChannels.get(id) ?? "unknown"})`)
                ];
                sendBotMessage(ctx.channel.id, { content: lines.length ? lines.join("\n") : "You haven't renamed anything." });
            }
        }
    ],

    async start() {
        names = (await DataStore.get<Names>(STORE_KEY)) ?? { guilds: {}, channels: {} };
        apply();
        for (const event of EVENTS) FluxDispatcher.subscribe(event, onChange);
        timer = setInterval(apply, REAPPLY_MS);
    },

    stop() {
        clearInterval(timer);
        for (const event of EVENTS) FluxDispatcher.unsubscribe(event, onChange);
        for (const id of [...originalGuilds.keys()]) restoreGuild(id);
        for (const id of [...originalChannels.keys()]) restoreChannel(id);
    }
});
