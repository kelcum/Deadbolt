/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { findByPropsLazy } from "@webpack";
import { ChannelStore, UserStore } from "@webpack/common";

const { closePrivateChannel } = findByPropsLazy("closePrivateChannel");

const KEEP_KEY = "Deadbolt_GroupCleanup_Keep";
const DAY = 24 * 60 * 60 * 1000;
const DISCORD_EPOCH = 1420070400000n;

const settings = definePluginSettings({
    staleMonths: {
        type: OptionType.SLIDER,
        description: "Months without a message before a group chat counts as dead.",
        markers: [1, 3, 6, 12, 24],
        default: 6
    }
});

let keep: string[] = [];

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const idTime = (id: string) => Number((BigInt(id) >> 22n) + DISCORD_EPOCH);

function groupName(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "Group chat";
    if (channel.name) return channel.name;
    const names = channel.recipients.map(id => UserStore.getUser(id)?.username).filter(Boolean).join(", ");
    return names || "Group chat";
}

function deadGroups() {
    const cutoff = Date.now() - settings.store.staleMonths * 30 * DAY;

    return ChannelStore.getSortedPrivateChannels()
        .filter(channel => channel.isMultiUserDM() && !keep.includes(channel.id))
        .map(channel => ({
            id: channel.id,
            name: groupName(channel.id),
            members: channel.recipients.length + 1,
            lastActive: idTime(channel.lastMessageId ?? channel.id)
        }))
        .filter(group => group.lastActive < cutoff)
        .sort((a, b) => a.lastActive - b.lastActive);
}

function monthsAgo(t: number) {
    const months = Math.floor((Date.now() - t) / (30 * DAY));
    return months < 1 ? "under a month ago" : `${months} month${months === 1 ? "" : "s"} ago`;
}

export default definePlugin({
    name: "Group DM cleanup",
    description: "Finds group chats that have been silent for months and lets you leave them in one go. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Chat", "Organisation"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "groupcleanup",
            description: "List group chats nobody has posted in for a long time.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const dead = deadGroups();
                if (!dead.length) {
                    return sendBotMessage(ctx.channel.id, { content: `No group chats have been silent for ${settings.store.staleMonths}+ months.` });
                }
                const lines = dead.slice(0, 20).map(g => `- **${g.name.slice(0, 40)}** - ${g.members} people, last message ${monthsAgo(g.lastActive)}`);
                sendBotMessage(ctx.channel.id, {
                    content: [
                        `**${dead.length} quiet group chat${dead.length === 1 ? "" : "s"}**`,
                        ...lines,
                        "",
                        "Use /groupcleanupleave to leave them all, or /groupcleankeep inside one to protect it. Leaving tells the others you left."
                    ].join("\n")
                });
            }
        },
        {
            name: "groupcleanupleave",
            description: "Leave every quiet group chat from /groupcleanup.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const dead = deadGroups();
                if (!dead.length) return sendBotMessage(ctx.channel.id, { content: "Nothing to leave right now." });
                if (!confirm(`Leave ${dead.length} quiet group chat${dead.length === 1 ? "" : "s"}? The other members will see that you left.`)) return;

                for (const group of dead) {
                    try {
                        closePrivateChannel(group.id);
                    } catch (error) {
                        console.error("[Group DM cleanup] could not leave", group.id, error);
                    }
                    await sleep(800);
                }
                sendBotMessage(ctx.channel.id, { content: `Left ${dead.length} group chat${dead.length === 1 ? "" : "s"}.` });
            }
        },
        {
            name: "groupcleankeep",
            description: "Never flag the group chat you run this in.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                if (!ctx.channel.isMultiUserDM()) {
                    return sendBotMessage(ctx.channel.id, { content: "Run this inside the group chat you want to protect." });
                }
                if (!keep.includes(ctx.channel.id)) keep.push(ctx.channel.id);
                await DataStore.set(KEEP_KEY, keep);
                sendBotMessage(ctx.channel.id, { content: "This group chat will never be flagged." });
            }
        },
        {
            name: "groupcleanreset",
            description: "Forget which group chats you protected.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                keep = [];
                await DataStore.del(KEEP_KEY);
                sendBotMessage(ctx.channel.id, { content: "Protected group chats cleared." });
            }
        }
    ],

    async start() {
        keep = (await DataStore.get<string[]>(KEEP_KEY)) ?? [];
    }
});
