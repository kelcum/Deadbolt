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

const STORE_KEY = "Deadbolt_ListeningStats";
const POLL_MS = 5000;
const LISTENING = 2; // Discord activity type for "Listening to ..."
const DAY = 24 * 60 * 60 * 1000;

const settings = definePluginSettings({
    minListenSeconds: {
        type: OptionType.SLIDER,
        description: "How long you need to listen to a song before it counts as a play.",
        markers: [10, 20, 30, 45, 60],
        default: 30
    },
    keepDays: {
        type: OptionType.SLIDER,
        description: "How many days of history to keep on this device.",
        markers: [30, 90, 180, 365],
        default: 365
    }
});

interface Entry {
    t: number;        // when the listen ended
    title: string;
    artists: string[];
    album: string;
    ms: number;       // time actually listened
}

interface Current {
    key: string;
    start?: number;   // activity start timestamp, used to spot a repeat of the same song
    title: string;
    artists: string[];
    album: string;
    startedAt: number;
    durationMs?: number;
}

let entries: Entry[] = [];
let current: Current | null = null;
let timer: ReturnType<typeof setInterval> | undefined;

function getListening() {
    const me = UserStore.getCurrentUser()?.id;
    if (!me) return null;

    const activity = PresenceStore.getActivities(me).find(a => a.type === LISTENING && a.details && a.state);
    if (!activity) return null;

    const title = activity.details as string;
    const artists = (activity.state as string).split(/;\s*/).filter(Boolean);
    const album = activity.assets?.large_text ?? "";
    const start = activity.timestamps?.start ? Number(activity.timestamps.start) : undefined;
    const end = activity.timestamps?.end ? Number(activity.timestamps.end) : undefined;

    return {
        key: `${title}|${artists.join(";")}`,
        start,
        title,
        artists,
        album,
        durationMs: start && end ? end - start : undefined
    };
}

async function save() {
    const cutoff = Date.now() - settings.store.keepDays * DAY;
    entries = entries.filter(e => e.t >= cutoff);
    await DataStore.set(STORE_KEY, entries);
}

function commit(now: number) {
    if (!current) return;
    let ms = now - current.startedAt;
    if (current.durationMs) ms = Math.min(ms, current.durationMs);

    if (ms >= settings.store.minListenSeconds * 1000) {
        entries.push({ t: now, title: current.title, artists: current.artists, album: current.album, ms });
        save();
    }
    current = null;
}

function tick() {
    const now = Date.now();
    const track = getListening();

    const changed = current && (
        !track
        || track.key !== current.key
        || (track.start && current.start && Math.abs(track.start - current.start) > POLL_MS * 2)
    );
    if (changed) commit(now);

    if (track && !current) current = { ...track, startedAt: now };
}

function formatTime(ms: number) {
    const mins = Math.round(ms / 60000);
    if (mins < 60) return `${mins}m`;
    return `${Math.floor(mins / 60)}h ${mins % 60}m`;
}

function top(map: Map<string, { plays: number; ms: number; }>, n = 5) {
    return [...map.entries()]
        .sort((a, b) => b[1].plays - a[1].plays || b[1].ms - a[1].ms)
        .slice(0, n)
        .map(([name, v], i) => `${i + 1}. ${name.slice(0, 60)} - ${v.plays} play${v.plays === 1 ? "" : "s"} (${formatTime(v.ms)})`);
}

function bump(map: Map<string, { plays: number; ms: number; }>, key: string, ms: number) {
    const v = map.get(key) ?? { plays: 0, ms: 0 };
    v.plays++;
    v.ms += ms;
    map.set(key, v);
}

function summarize(period: string) {
    const now = new Date();
    const since = {
        today: new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime(),
        week: now.getTime() - 7 * DAY,
        month: now.getTime() - 30 * DAY,
        all: 0
    }[period] ?? now.getTime() - 7 * DAY;

    const rows = entries.filter(e => e.t >= since);
    if (!rows.length) return "No listening history for that period yet. Play something and check back!";

    const artists = new Map<string, { plays: number; ms: number; }>();
    const tracks = new Map<string, { plays: number; ms: number; }>();
    let total = 0;

    for (const e of rows) {
        total += e.ms;
        bump(tracks, `${e.title} - ${e.artists[0] ?? "Unknown"}`, e.ms);
        for (const a of e.artists) bump(artists, a, e.ms);
    }

    return [
        `**Listening stats (${period})**`,
        `${rows.length} plays · ${formatTime(total)} listened`,
        "",
        "**Top artists**",
        ...top(artists),
        "",
        "**Top tracks**",
        ...top(tracks)
    ].join("\n");
}

export default definePlugin({
    name: "Listening stats",
    description: "Keeps a local log of what you listen to and shows your top artists and tracks with /listeningstats. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Music", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "listeningstats",
            description: "Show your top artists and tracks.",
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
            name: "listeningstatsclear",
            description: "Delete all stored listening history on this device.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                entries = [];
                await DataStore.del(STORE_KEY);
                sendBotMessage(ctx.channel.id, { content: "Listening history cleared." });
            }
        }
    ],

    async start() {
        entries = (await DataStore.get<Entry[]>(STORE_KEY)) ?? [];
        timer = setInterval(tick, POLL_MS);
        tick();
    },

    stop() {
        clearInterval(timer);
        commit(Date.now());
        current = null;
    }
});
