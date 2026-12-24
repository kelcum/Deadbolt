import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const KEEP_KEY = "Deadbolt_GroupCleanup_Keep";
const GROUP_DM = 3;
const DAY = 24 * 60 * 60 * 1000;

migratePluginSettings("GroupDMCleanup", "Group DM cleanup");

const settings = definePluginSettings({
    staleMonths: {
        type: OptionType.SLIDER,
        description: "Months without a message before a group chat counts as dead.",
        markers: [1, 3, 6, 12, 24],
        default: 6,
    }
});

let keep: string[] = [];

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

const recipientsOf = (channel: Record<string, any>): string[] => channel.recipient_ids ?? channel.recipients?.map((user: { id: string; }) => user.id) ?? [];

function groupName(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "Group chat";
    if (channel.name) return channel.name;
    const names = recipientsOf(channel).map(id => UserStore.getUser(id)?.username).filter(Boolean).join(", ");
    return names || "Group chat";
}

function deadGroups() {
    const cutoff = Date.now() - settings.store.staleMonths * 30 * DAY;

    return ChannelStore.getChannels()
        .filter(channel => channel.type === GROUP_DM && channel.last_message_id && !keep.includes(channel.id))
        .map(channel => ({
            id: channel.id,
            name: groupName(channel.id),
            members: recipientsOf(channel).length + 1,
            lastActive: timestampFromSnowflake(channel.last_message_id),
        }))
        .filter(group => group.lastActive < cutoff)
        .sort((a, b) => a.lastActive - b.lastActive);
}

function monthsAgo(t: number) {
    const months = Math.floor((Date.now() - t) / (30 * DAY));
    return months < 1 ? "under a month ago" : `${months} month${months === 1 ? "" : "s"} ago`;
}

async function leave(ids: string[], replyIn: string) {
    let left = 0;
    for (const id of ids) {
        await RestAPI.del({ url: `/channels/${id}` }).then(() => left++, () => { });
        await sleep(800);
    }
    sendBotMessage(replyIn, { content: `Left ${left} of ${ids.length} group chat${ids.length === 1 ? "" : "s"}.` });
}

definePlugin({
    name: "GroupDMCleanup",
    description: "Finds group chats that have been silent for months and lets you leave them in one go. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Chat", "Organisation"],
    settings,
    commands: [
        {
            name: "groupcleanup",
            description: "List group chats nobody has posted in for a long time.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const dead = deadGroups();
                if (!dead.length) {
                    { sendBotMessage(ctx.channel.id, { content: `No group chats have been silent for ${settings.store.staleMonths}+ months.` }); return; }
                }
                const lines = dead.slice(0, 20).map(g => `- **${g.name.slice(0, 40)}** - ${g.members} people, last message ${monthsAgo(g.lastActive)}`);
                sendBotMessage(ctx.channel.id, {
                    content: [
                        `**${dead.length} quiet group chat${dead.length === 1 ? "" : "s"}**`,
                        ...lines,
                        "",
                        "Use /groupcleanupleave to leave them all, or /groupcleankeep inside one to protect it. Leaving tells the others you left.",
                    ].join("\n"),
                });
            }
        },
        {
            name: "groupcleanupleave",
            description: "Leave every quiet group chat from /groupcleanup.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const dead = deadGroups();
                if (!dead.length) { sendBotMessage(ctx.channel.id, { content: "Nothing to leave right now." }); return; }
                confirmAction({
                    title: "Leave quiet group chats",
                    body: `Leave ${dead.length} quiet group chat${dead.length === 1 ? "" : "s"}: ${dead.slice(0, 20).map(group => group.name.slice(0, 40)).join(", ")}${dead.length > 20 ? ` and ${dead.length - 20} more` : ""}? The other members will see that you left.`,
                    confirmText: "Leave",
                    onConfirm: () => { leave(dead.map(group => group.id), ctx.channel.id); },
                });
            }
        },
        {
            name: "groupcleankeep",
            description: "Never flag the group chat you run this in.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                if (ChannelStore.getChannel(ctx.channel.id)?.type !== GROUP_DM) {
                    { sendBotMessage(ctx.channel.id, { content: "Run this inside the group chat you want to protect." }); return; }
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
        },
    ],

    async start() {
        keep = (await DataStore.get<string[]>(KEEP_KEY)) ?? [];
    }
});
