/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { ChannelStore, RelationshipStore, showToast, UserStore } from "@webpack/common";

const SNOOZE_KEY = "Deadbolt_Reconnect_Snoozed";
const NUDGE_KEY = "Deadbolt_Reconnect_LastNudge";
const DAY = 24 * 60 * 60 * 1000;
const CHECK_MS = 6 * 60 * 60 * 1000;
const DISCORD_EPOCH = 1420070400000n;

const settings = definePluginSettings({
    monthsThreshold: {
        type: OptionType.SLIDER,
        description: "How many months of silence before a friend shows up as someone to reconnect with.",
        markers: [1, 2, 3, 6, 12],
        default: 3
    },
    nudges: {
        type: OptionType.BOOLEAN,
        description: "Show a gentle popup now and then reminding you of a friend you haven't talked to.",
        default: true
    },
    nudgeEveryDays: {
        type: OptionType.SLIDER,
        description: "Minimum days between popups.",
        markers: [1, 3, 7, 14, 30],
        default: 7
    }
});

interface QuietFriend {
    id: string;
    name: string;
    lastTalked: number; // time of the last message in your DM
}

let snoozed: string[] = [];
let lastNudge = 0;
let checkTimer: ReturnType<typeof setInterval> | undefined;
let startTimeout: ReturnType<typeof setTimeout> | undefined;

const idTime = (id: string) => Number((BigInt(id) >> 22n) + DISCORD_EPOCH);

function ago(t: number) {
    const days = Math.floor((Date.now() - t) / DAY);
    if (days < 60) return `${days} days`;
    const months = Math.floor(days / 30);
    return months < 24 ? `${months} months` : `${Math.floor(months / 12)} years`;
}

function nameOf(id: string) {
    const user = UserStore.getUser(id);
    return user?.globalName ?? user?.username ?? "Someone";
}

// friends whose DM has had no messages for a while (friends with no DM history are skipped)
function quietFriends(months: number): QuietFriend[] {
    const cutoff = Date.now() - months * 30 * DAY;
    const result: QuietFriend[] = [];

    for (const id of RelationshipStore.getFriendIDs()) {
        if (snoozed.includes(id)) continue;
        const dmId = ChannelStore.getDMFromUserId(id);
        const lastMessageId = dmId ? ChannelStore.getChannel(dmId)?.lastMessageId : null;
        if (!lastMessageId) continue;

        const lastTalked = idTime(lastMessageId);
        if (lastTalked < cutoff) result.push({ id, name: nameOf(id), lastTalked });
    }
    return result.sort((a, b) => a.lastTalked - b.lastTalked);
}

async function nudge() {
    if (!settings.store.nudges || Date.now() - lastNudge < settings.store.nudgeEveryDays * DAY) return;

    const quiet = quietFriends(settings.store.monthsThreshold);
    if (!quiet.length) return;

    const [first] = quiet;
    const others = quiet.length - 1;
    showToast({
        text: `You haven't talked to ${first.name} in ${ago(first.lastTalked)}.${others ? ` ${others} other friend${others === 1 ? "" : "s"} too, see /reconnect.` : " Say hi!"}`,
        variant: "default",
        duration: 8000
    });

    lastNudge = Date.now();
    await DataStore.set(NUDGE_KEY, lastNudge);
}

export default definePlugin({
    name: "Reconnect nudges",
    description: "Reminds you of friends you haven't messaged in a while, using only your own DM history. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Friends", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "reconnect",
            description: "List friends you haven't talked to in a while.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "months",
                description: "Months of silence to look for (defaults to your setting).",
                type: ApplicationCommandOptionType.INTEGER
            }],
            execute(opts, ctx) {
                const months = findOption<number>(opts, "months", settings.store.monthsThreshold);
                const quiet = quietFriends(months);
                if (!quiet.length) {
                    return sendBotMessage(ctx.channel.id, { content: `Nobody has been quiet for ${months}+ months. Nice!` });
                }

                const lines = quiet.slice(0, 10).map((f, i) => `${i + 1}. **${f.name}** - last message ${ago(f.lastTalked)} ago`);
                const more = quiet.length - lines.length;
                sendBotMessage(ctx.channel.id, {
                    content: [
                        `**Friends to reconnect with (${months}+ months quiet)**`,
                        ...lines,
                        more > 0 ? `...and ${more} more.` : "",
                        "Friends with no DM history aren't listed. Use /reconnectsnooze to hide someone."
                    ].filter(Boolean).join("\n")
                });
            }
        },
        {
            name: "reconnectsnooze",
            description: "Stop reminding you about a friend.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "user",
                description: "The friend to hide from reminders.",
                type: ApplicationCommandOptionType.USER,
                required: true
            }],
            async execute(opts, ctx) {
                const id = findOption<string>(opts, "user", "");
                if (id && !snoozed.includes(id)) snoozed.push(id);
                await DataStore.set(SNOOZE_KEY, snoozed);
                sendBotMessage(ctx.channel.id, { content: `Okay, no more reminders about **${nameOf(id)}**.` });
            }
        },
        {
            name: "reconnectreset",
            description: "Bring back everyone you snoozed.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                snoozed = [];
                await DataStore.del(SNOOZE_KEY);
                sendBotMessage(ctx.channel.id, { content: "Snoozed friends are back on the list." });
            }
        }
    ],

    async start() {
        snoozed = (await DataStore.get<string[]>(SNOOZE_KEY)) ?? [];
        lastNudge = (await DataStore.get<number>(NUDGE_KEY)) ?? 0;

        // give Discord time to load your friends and DMs first
        startTimeout = setTimeout(nudge, 15000);
        checkTimer = setInterval(nudge, CHECK_MS);
    },

    stop() {
        clearTimeout(startTimeout);
        clearInterval(checkTimer);
    }
});
