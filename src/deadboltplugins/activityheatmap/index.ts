/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { FluxDispatcher, GuildStore } from "@webpack/common";

const GRIDS_KEY = "Deadbolt_Heatmap_Grids";
const SINCE_KEY = "Deadbolt_Heatmap_Since";
const FLUSH_MS = 60000;
const SLOTS = 7 * 24;
const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const LEVELS = ["·", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

const settings = definePluginSettings({
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Don't count messages sent by bots.",
        default: true
    }
});

interface MessageCreate {
    optimistic?: boolean;
    message?: { guild_id?: string; timestamp?: string; author?: { bot?: boolean; }; };
}

// guild id -> message counts for each hour of the week (Monday 00:00 is slot 0)
let grids: Record<string, number[]> = {};
let since = Date.now();
let dirty = false;
let flushTimer: ReturnType<typeof setInterval> | undefined;

async function flush() {
    if (!dirty) return;
    dirty = false;
    await DataStore.set(GRIDS_KEY, grids);
}

function slotOf(date: Date) {
    return ((date.getDay() + 6) % 7) * 24 + date.getHours();
}

function onMessage({ optimistic, message }: MessageCreate) {
    if (optimistic || !message?.guild_id) return;
    if (settings.store.ignoreBots && message.author?.bot) return;

    const sent = new Date(message.timestamp ?? Date.now());
    let grid = grids[message.guild_id];
    if (!grid) {
        grid = new Array<number>(SLOTS).fill(0);
        grids[message.guild_id] = grid;
    }
    grid[slotOf(Number.isNaN(sent.getTime()) ? new Date() : sent)]++;
    dirty = true;
}

function combine(ids: string[]) {
    const total = new Array<number>(SLOTS).fill(0);
    for (const id of ids) {
        grids[id]?.forEach((n, i) => { total[i] += n; });
    }
    return total;
}

function render(title: string, grid: number[]) {
    const count = grid.reduce((a, b) => a + b, 0);
    if (!count) return `No messages seen yet for ${title}. Check back after the app has been open a while.`;

    const max = Math.max(...grid);
    const rows = DAYS.map((day, d) => {
        const cells = grid.slice(d * 24, d * 24 + 24).map(n => LEVELS[n ? Math.max(1, Math.round((n / max) * 8)) : 0]);
        return `${day}  ${cells.join("")}`;
    });

    const best = grid
        .map((n, i) => ({ n, i }))
        .sort((a, b) => b.n - a.n)
        .slice(0, 3)
        .map(({ i }) => `${DAYS[Math.floor(i / 24)]} ${String(i % 24).padStart(2, "0")}:00`);

    return [
        `**Activity heatmap: ${title}**`,
        "```",
        "     0     6     12    18",
        ...rows,
        "```",
        `Busiest hours: ${best.join(", ")} (your local time)`,
        `Based on ${count} messages seen since ${new Date(since).toLocaleDateString()}.`
    ].join("\n");
}

export default definePlugin({
    name: "Activity heatmap",
    description: "Shows when a server is busiest, based on the messages your client has seen, so you know when to post. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Servers", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "heatmap",
            description: "Show when this server is most active.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "scope",
                description: "Which servers to include.",
                type: ApplicationCommandOptionType.STRING,
                choices: [
                    { name: "server", label: "this server", value: "server" },
                    { name: "all", label: "all servers combined", value: "all" }
                ]
            }],
            execute(opts, ctx) {
                const scope = findOption<string>(opts, "scope", "server");
                const guildId = ctx.guild?.id;

                if (scope === "all" || !guildId) {
                    return sendBotMessage(ctx.channel.id, { content: render("all servers", combine(Object.keys(grids))) });
                }
                sendBotMessage(ctx.channel.id, { content: render(GuildStore.getGuild(guildId).name, combine([guildId])) });
            }
        },
        {
            name: "heatmapclear",
            description: "Delete all stored activity data.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                grids = {};
                since = Date.now();
                await DataStore.set(GRIDS_KEY, grids);
                await DataStore.set(SINCE_KEY, since);
                sendBotMessage(ctx.channel.id, { content: "Activity data cleared." });
            }
        }
    ],

    async start() {
        grids = (await DataStore.get<Record<string, number[]>>(GRIDS_KEY)) ?? {};
        const savedSince = await DataStore.get<number>(SINCE_KEY);
        if (savedSince) since = savedSince;
        else await DataStore.set(SINCE_KEY, since);

        FluxDispatcher.subscribe("MESSAGE_CREATE", onMessage);
        flushTimer = setInterval(flush, FLUSH_MS);
    },

    async stop() {
        FluxDispatcher.unsubscribe("MESSAGE_CREATE", onMessage);
        clearInterval(flushTimer);
        await flush();
    }
});
