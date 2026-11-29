/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { PresenceStore, showToast, UserStore } from "@webpack/common";

const STORE_KEY = "Deadbolt_ListeningStreaks";
const POLL_MS = 5000;
const LISTENING = 2; // Discord activity type for "Listening to ..."
const DAY = 24 * 60 * 60 * 1000;
const MILESTONES = [3, 7, 14, 30, 60, 100, 200, 365];

const settings = definePluginSettings({
    minMinutesPerDay: {
        type: OptionType.SLIDER,
        description: "Minutes you need to listen in a day for it to count toward your streak.",
        markers: [1, 5, 10, 20, 30, 60],
        default: 5
    },
    minListenSeconds: {
        type: OptionType.SLIDER,
        description: "How long you need to listen to a song before it counts as a play.",
        markers: [10, 20, 30, 45, 60],
        default: 30
    },
    showToasts: {
        type: OptionType.BOOLEAN,
        description: "Show a small popup when you hit a streak milestone (3, 7, 14, 30 days...).",
        default: true
    },
    toastNewTracks: {
        type: OptionType.BOOLEAN,
        description: "Show a popup the first time you play a song this plugin hasn't seen before.",
        default: false
    }
});

interface Data {
    days: Record<string, { ms: number; plays: number; }>; // "YYYY-MM-DD" -> totals
    seen: Record<string, number>;                         // track key -> first time we saw it
}

interface Current {
    key: string;
    start?: number;
    title: string;
    startedAt: number;
    durationMs?: number;
}

let data: Data = { days: {}, seen: {} };
let current: Current | null = null;
let timer: ReturnType<typeof setInterval> | undefined;

const save = () => DataStore.set(STORE_KEY, data);

function dateKey(d: Date | number) {
    const x = new Date(d);
    return `${x.getFullYear()}-${String(x.getMonth() + 1).padStart(2, "0")}-${String(x.getDate()).padStart(2, "0")}`;
}

const qualifies = (key: string) => (data.days[key]?.ms ?? 0) >= settings.store.minMinutesPerDay * 60000;

function streaks() {
    // current streak: today counts if you've listened, otherwise it's still alive until the day ends
    let cur = 0;
    const d = new Date();
    d.setHours(12, 0, 0, 0);
    if (!qualifies(dateKey(d))) d.setDate(d.getDate() - 1);
    while (qualifies(dateKey(d))) {
        cur++;
        d.setDate(d.getDate() - 1);
    }

    const keys = Object.keys(data.days).filter(qualifies).sort();
    let best = 0, run = 0;
    let prev: Date | null = null;
    for (const k of keys) {
        const dt = new Date(`${k}T12:00:00`);
        run = prev && Math.round((+dt - +prev) / DAY) === 1 ? run + 1 : 1;
        best = Math.max(best, run);
        prev = dt;
    }
    return { cur, best, total: keys.length };
}

function toast(message: string) {
    showToast({ text: message, variant: "success" });
}

function getListening() {
    const me = UserStore.getCurrentUser()?.id;
    if (!me) return null;
    const a = PresenceStore.getActivities(me).find(x => x.type === LISTENING && x.details && x.state);
    if (!a) return null;
    const start = a.timestamps?.start ? Number(a.timestamps.start) : undefined;
    const end = a.timestamps?.end ? Number(a.timestamps.end) : undefined;
    return {
        key: `${a.details}|${a.state}`,
        start,
        title: a.details as string,
        durationMs: start && end ? end - start : undefined
    };
}

function commit(now: number) {
    if (!current) return;
    let ms = now - current.startedAt;
    if (current.durationMs) ms = Math.min(ms, current.durationMs);
    const { key, title } = current;
    current = null;
    if (ms < settings.store.minListenSeconds * 1000) return;

    const dayKey = dateKey(now);
    const day = data.days[dayKey] ?? { ms: 0, plays: 0 };
    const before = day.ms;
    day.ms += ms;
    day.plays++;
    data.days[dayKey] = day;

    const minMs = settings.store.minMinutesPerDay * 60000;
    if (before < minMs && day.ms >= minMs && settings.store.showToasts) {
        const { cur } = streaks();
        if (MILESTONES.includes(cur)) toast(`${cur}-day listening streak! Keep it going.`);
    }

    if (!data.seen[key]) {
        data.seen[key] = now;
        if (settings.store.toastNewTracks) toast(`First time listening to ${title.slice(0, 50)}.`);
    }
    save();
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
    return mins < 60 ? `${mins}m` : `${Math.floor(mins / 60)}h ${mins % 60}m`;
}

function recap() {
    const now = Date.now();
    let daysListened = 0, ms = 0, plays = 0;
    let bestDay = "", bestMs = 0;
    for (let i = 0; i < 7; i++) {
        const key = dateKey(now - i * DAY);
        const day = data.days[key];
        if (!day) continue;
        daysListened++;
        ms += day.ms;
        plays += day.plays;
        if (day.ms > bestMs) {
            bestMs = day.ms;
            bestDay = new Date(now - i * DAY).toLocaleDateString(undefined, { weekday: "long" });
        }
    }
    if (!plays) return "No listening recorded in the last 7 days.";

    const newTracks = Object.values(data.seen).filter(t => t >= now - 7 * DAY).length;
    return [
        "**Weekly listening recap**",
        `${daysListened}/7 days listened · ${plays} plays · ${formatTime(ms)} total`,
        `Busiest day: ${bestDay} (${formatTime(bestMs)})`,
        `New songs discovered: ${newTracks}`
    ].join("\n");
}

export default definePlugin({
    name: "Listening streaks",
    description: "Tracks how many days in a row you listen to music, with milestone popups and a weekly recap. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Media", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "streak",
            description: "Show your listening streak.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const { cur, best, total } = streaks();
                const needed = settings.store.minMinutesPerDay;
                sendBotMessage(ctx.channel.id, {
                    content: [
                        "**Listening streak**",
                        `Current: ${cur} day${cur === 1 ? "" : "s"}`,
                        `Longest: ${best} day${best === 1 ? "" : "s"}`,
                        `Total days listened: ${total}`,
                        `(A day counts once you've listened ${needed}+ minutes.)`
                    ].join("\n")
                });
            }
        },
        {
            name: "listeningrecap",
            description: "Show a recap of your last 7 days of listening.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                sendBotMessage(ctx.channel.id, { content: recap() });
            }
        },
        {
            name: "streakclear",
            description: "Reset your streak data on this device.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                data = { days: {}, seen: {} };
                await DataStore.del(STORE_KEY);
                sendBotMessage(ctx.channel.id, { content: "Streak data cleared." });
            }
        }
    ],

    async start() {
        data = (await DataStore.get<Data>(STORE_KEY)) ?? { days: {}, seen: {} };
        timer = setInterval(tick, POLL_MS);
        tick();
    },

    stop() {
        clearInterval(timer);
        commit(Date.now());
    }
});
