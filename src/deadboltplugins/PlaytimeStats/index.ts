/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { PresenceStore, UserStore } from "@webpack/common";

const STORE_KEY = "Deadbolt_Playtime";
const POLL_MS = 10000;
const PLAYING = 0; // Discord activity type for "Playing ..."
const DAY = 24 * 60 * 60 * 1000;

const settings = definePluginSettings({
    minSessionMinutes: {
        type: OptionType.SLIDER,
        description: "Sessions shorter than this are ignored.",
        markers: [1, 2, 5, 10, 15],
        default: 2
    },
    keepDays: {
        type: OptionType.SLIDER,
        description: "How many days of history to keep on this device.",
        markers: [30, 90, 180, 365],
        default: 365
    }
});

interface Session {
    t: number;     // when the session ended
    game: string;
    ms: number;
}

let sessions: Session[] = [];
const active = new Map<string, number>(); // game -> when we first saw it
let timer: ReturnType<typeof setInterval> | undefined;

function getGames() {
    const me = UserStore.getCurrentUser()?.id;
    if (!me) return new Set<string>();
    return new Set(
        PresenceStore.getActivities(me)
            .filter(a => a.type === PLAYING && a.name)
            .map(a => a.name)
    );
}

async function save() {
    const cutoff = Date.now() - settings.store.keepDays * DAY;
    sessions = sessions.filter(s => s.t >= cutoff);
    await DataStore.set(STORE_KEY, sessions);
}

function endSession(game: string, now: number) {
    const startedAt = active.get(game);
    active.delete(game);
    if (startedAt === undefined) return;

    const ms = now - startedAt;
    if (ms >= settings.store.minSessionMinutes * 60000) {
        sessions.push({ t: now, game, ms });
        save();
    }
}

function tick() {
    const now = Date.now();
    const games = getGames();

    for (const game of [...active.keys()]) {
        if (!games.has(game)) endSession(game, now);
    }
    for (const game of games) {
        if (!active.has(game)) active.set(game, now);
    }
}

function formatTime(ms: number) {
    const mins = Math.round(ms / 60000);
    if (mins < 60) return `${mins}m`;
    return `${Math.floor(mins / 60)}h ${mins % 60}m`;
}

function summarize(period: string) {
    const now = new Date();
    const since = {
        today: new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime(),
        week: now.getTime() - 7 * DAY,
        month: now.getTime() - 30 * DAY,
        all: 0
    }[period] ?? now.getTime() - 7 * DAY;

    const rows = sessions.filter(s => s.t >= since);
    if (!rows.length) return "No playtime recorded for that period yet. Go play something!";

    const games = new Map<string, { sessions: number; ms: number; }>();
    let total = 0;
    for (const s of rows) {
        total += s.ms;
        const g = games.get(s.game) ?? { sessions: 0, ms: 0 };
        g.sessions++;
        g.ms += s.ms;
        games.set(s.game, g);
    }

    const top = [...games.entries()]
        .sort((a, b) => b[1].ms - a[1].ms)
        .slice(0, 10)
        .map(([name, g], i) => `${i + 1}. ${name.slice(0, 60)} - ${formatTime(g.ms)} (${g.sessions} session${g.sessions === 1 ? "" : "s"})`);

    return [
        `**Playtime (${period})**`,
        `${formatTime(total)} across ${rows.length} session${rows.length === 1 ? "" : "s"}`,
        "",
        ...top
    ].join("\n");
}

export default definePlugin({
    name: "Playtime tracker",
    description: "Logs how long you play each game and shows your top games with /playtime. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Activity", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "playtime",
            description: "Show how long you've played your games.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "period",
                description: "Time range to summarize.",
                type: ApplicationCommandOptionType.STRING,
                choices: [
                    { name: "today", label: "today", value: "today" },
                    { name: "week", label: "week", value: "week" },
                    { name: "month", label: "month", value: "month" },
                    { name: "all", label: "all time", value: "all" }
                ]
            }],
            execute(opts, ctx) {
                sendBotMessage(ctx.channel.id, { content: summarize(findOption(opts, "period", "week")) });
            }
        },
        {
            name: "playtimeclear",
            description: "Delete all stored playtime history on this device.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                sessions = [];
                await DataStore.del(STORE_KEY);
                sendBotMessage(ctx.channel.id, { content: "Playtime history cleared." });
            }
        }
    ],

    async start() {
        sessions = (await DataStore.get<Session[]>(STORE_KEY)) ?? [];
        timer = setInterval(tick, POLL_MS);
        tick();
    },

    stop() {
        clearInterval(timer);
        const now = Date.now();
        for (const game of [...active.keys()]) endSession(game, now);
    }
});
