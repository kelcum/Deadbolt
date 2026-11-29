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

const STORE_KEY = "Deadbolt_TasteCompare";
const LISTENING_STATS_KEY = "Deadbolt_ListeningStats"; // one-time import from the Listening stats plugin
const PREFIX = "DBTASTE1:";
const POLL_MS = 5000;
const LISTENING = 2; // Discord activity type for "Listening to ..."

const settings = definePluginSettings({
    codeArtists: {
        type: OptionType.SLIDER,
        description: "How many of your top artists go into a taste code you share.",
        markers: [10, 20, 25, 30, 50],
        default: 25
    },
    minListenSeconds: {
        type: OptionType.SLIDER,
        description: "How long you need to listen to a song before it counts as a play.",
        markers: [10, 20, 30, 45, 60],
        default: 30
    }
});

type Counts = Record<string, number>; // artist -> plays

interface Current {
    key: string;
    start?: number;
    artists: string[];
    startedAt: number;
    durationMs?: number;
}

let counts: Counts = {};
let current: Current | null = null;
let timer: ReturnType<typeof setInterval> | undefined;

const save = () => DataStore.set(STORE_KEY, counts);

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
        artists: (a.state as string).split(/;\s*/).filter(Boolean),
        durationMs: start && end ? end - start : undefined
    };
}

function commit(now: number) {
    if (!current) return;
    let ms = now - current.startedAt;
    if (current.durationMs) ms = Math.min(ms, current.durationMs);
    const { artists } = current;
    current = null;
    if (ms < settings.store.minListenSeconds * 1000) return;

    for (const a of artists) counts[a] = (counts[a] ?? 0) + 1;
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

function topOf(map: Counts | Map<string, number>, n: number): [string, number][] {
    const entries = map instanceof Map ? [...map.entries()] : Object.entries(map);
    return entries.sort((a, b) => b[1] - a[1]).slice(0, n);
}

function encode() {
    const payload = { v: 1, a: topOf(counts, settings.store.codeArtists) };
    const bytes = new TextEncoder().encode(JSON.stringify(payload));
    let bin = "";
    bytes.forEach(b => { bin += String.fromCharCode(b); });
    return PREFIX + btoa(bin);
}

// returns lowercase artist -> { name, plays }, or null if the code isn't valid
function decode(raw: string) {
    try {
        const code = raw.trim().replace(/^`+|`+$/g, "").trim();
        if (!code.startsWith(PREFIX) || code.length > 6000) return null;
        const bin = atob(code.slice(PREFIX.length));
        const bytes = Uint8Array.from(bin, c => c.charCodeAt(0));
        const data = JSON.parse(new TextDecoder().decode(bytes));
        if (!Array.isArray(data?.a)) return null;

        const map = new Map<string, { name: string; plays: number; }>();
        for (const row of data.a.slice(0, 50)) {
            if (!Array.isArray(row) || typeof row[0] !== "string" || !Number.isFinite(row[1])) continue;
            const name = row[0].slice(0, 60);
            map.set(name.toLowerCase(), { name, plays: Math.max(1, Math.floor(row[1])) });
        }
        return map.size ? map : null;
    } catch {
        return null;
    }
}

function compare(theirs: Map<string, { name: string; plays: number; }>) {
    const mine = new Map(topOf(counts, 50).map(([name, plays]) => [name.toLowerCase(), { name, plays }]));
    if (!mine.size) return "You don't have any listening history yet. Play some music first, then try again.";

    // cosine similarity, using sqrt so one heavily played artist doesn't dominate
    let dot = 0;
    for (const [k, a] of mine) {
        const b = theirs.get(k);
        if (b) dot += Math.sqrt(a.plays) * Math.sqrt(b.plays);
    }
    const norm = (m: Map<string, { plays: number; }>) => Math.sqrt([...m.values()].reduce((s, v) => s + v.plays, 0));
    const score = Math.round((dot / (norm(mine) * norm(theirs) || 1)) * 100);

    const shared = [...mine.entries()]
        .filter(([k]) => theirs.has(k))
        .map(([k, a]) => ({ name: a.name, you: a.plays, them: theirs.get(k)!.plays }))
        .sort((a, b) => (b.you + b.them) - (a.you + a.them));
    const onlyThem = [...theirs.entries()].filter(([k]) => !mine.has(k)).map(([, v]) => v).sort((a, b) => b.plays - a.plays);
    const onlyYou = [...mine.entries()].filter(([k]) => !theirs.has(k)).map(([, v]) => v).sort((a, b) => b.plays - a.plays);

    const vibe = score >= 80 ? "musical twins" : score >= 50 ? "lots in common" : score >= 20 ? "some overlap" : "very different tastes";
    return [
        `**Taste match: ${score}%** (${vibe})`,
        `${shared.length} artist${shared.length === 1 ? "" : "s"} in common`,
        "",
        `**You both listen to:** ${shared.slice(0, 8).map(s => `${s.name} (you ${s.you} · them ${s.them})`).join(", ") || "nobody yet"}`,
        `**Only they listen to:** ${onlyThem.slice(0, 5).map(s => s.name).join(", ") || "-"}`,
        `**Only you listen to:** ${onlyYou.slice(0, 5).map(s => s.name).join(", ") || "-"}`
    ].join("\n");
}

export default definePlugin({
    name: "Taste compare",
    description: "Make a shareable code of your top artists and compare it against a friend's to see how your music taste matches. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Media", "Friends"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "tastecode",
            description: "Get a code of your top artists to send to a friend.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                if (!Object.keys(counts).length) {
                    return sendBotMessage(ctx.channel.id, { content: "No listening history yet. Play some music first!" });
                }
                sendBotMessage(ctx.channel.id, {
                    content: `Your taste code (only you can see this message). Copy it and send it to a friend if you want to compare:\n\`\`\`\n${encode()}\n\`\`\``
                });
            }
        },
        {
            name: "tastecompare",
            description: "Compare your taste against a friend's taste code.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "code",
                description: "The code your friend got from /tastecode.",
                type: ApplicationCommandOptionType.STRING,
                required: true
            }],
            execute(opts, ctx) {
                const theirs = decode(findOption(opts, "code", ""));
                sendBotMessage(ctx.channel.id, {
                    content: theirs ? compare(theirs) : "That doesn't look like a valid taste code. Ask your friend to run /tastecode again."
                });
            }
        },
        {
            name: "tasteclear",
            description: "Delete your stored artist history on this device.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                counts = {};
                await DataStore.del(STORE_KEY);
                sendBotMessage(ctx.channel.id, { content: "Taste data cleared." });
            }
        }
    ],

    async start() {
        counts = (await DataStore.get<Counts>(STORE_KEY)) ?? {};

        // first run: borrow history from the Listening stats plugin if it has any
        if (!Object.keys(counts).length) {
            const legacy = await DataStore.get<{ artists?: string[]; }[]>(LISTENING_STATS_KEY);
            if (Array.isArray(legacy)) {
                for (const entry of legacy) {
                    for (const a of entry.artists ?? []) counts[a] = (counts[a] ?? 0) + 1;
                }
                if (Object.keys(counts).length) await save();
            }
        }

        timer = setInterval(tick, POLL_MS);
        tick();
    },

    stop() {
        clearInterval(timer);
        commit(Date.now());
    }
});
