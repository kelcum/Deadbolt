/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { ChannelStore, FluxDispatcher, RestAPI, showToast, UserStore } from "@webpack/common";

const STORE_KEY = "Deadbolt_SongRecs";
const LAST_SEEN_KEY = "Deadbolt_SongRecs_LastSeen";
const DM = 1;
const GROUP_DM = 3;
const DAY = 24 * 60 * 60 * 1000;
const HEARTBEAT_MS = 60000;
const DISCORD_EPOCH = 1420070400000n;

// Spotify, Apple Music, YouTube / YT Music, Bandcamp, SoundCloud, Tidal, Deezer, song.link
const MUSIC_LINK = /https?:\/\/(?:open\.spotify\.com\/(?:intl-[a-z]+\/)?(?:track|album|playlist|artist|episode)\/[\w-]+|music\.apple\.com\/[^\s<>]+|(?:music\.)?youtube\.com\/(?:watch|playlist)\?[^\s<>]+|youtu\.be\/[^\s<>]+|[\w-]+\.bandcamp\.com\/[^\s<>]+|soundcloud\.com\/[^\s<>]+|tidal\.com\/[^\s<>]+|deezer\.com\/[^\s<>]+|song\.link\/[^\s<>]+)/gi;

const settings = definePluginSettings({
    includeGroupDMs: {
        type: OptionType.BOOLEAN,
        description: "Also collect music links from group DMs.",
        default: false
    },
    maxStored: {
        type: OptionType.SLIDER,
        description: "Maximum recommendations to keep.",
        markers: [25, 50, 100, 200],
        default: 100
    },
    catchUp: {
        type: OptionType.BOOLEAN,
        description: "When Discord opens or reconnects, check your DMs for music links you missed while it was closed.",
        default: true
    },
    firstRunBackfillDays: {
        type: OptionType.SLIDER,
        description: "The very first time, how many days back to look for missed recommendations (0 = start from now).",
        markers: [0, 1, 3, 7, 14],
        default: 3
    },
    maxChannels: {
        type: OptionType.SLIDER,
        description: "Most DM conversations to check per catch-up. Lower is gentler on Discord's rate limits.",
        markers: [10, 25, 50, 100],
        default: 50
    },
    toastOnCatchUp: {
        type: OptionType.BOOLEAN,
        description: "Show a popup when catching up finds new recommendations.",
        default: true
    }
});

interface Rec {
    id: string;       // message id
    url: string;
    fromId: string;
    from: string;
    t: number;        // when the message was sent
    title?: string;
    done: boolean;
}

let recs: Rec[] = [];
let lastSeen: number | null = null;   // last moment we know we were connected and up to date
let caughtUp = false;                 // only advance lastSeen while this is true, so gaps are never skipped
let catching = false;
let heartbeat: ReturnType<typeof setInterval> | undefined;
let startTimeout: ReturnType<typeof setTimeout> | undefined;

const sleep = (ms: number) => new Promise(r => setTimeout(r, ms));
const save = () => DataStore.set(STORE_KEY, recs);
const saveLastSeen = () => DataStore.set(LAST_SEEN_KEY, lastSeen);

const idTime = (id: string) => Number((BigInt(id) >> 22n) + DISCORD_EPOCH);
const timeToId = (ms: number) => ((BigInt(Math.max(ms, 0)) - DISCORD_EPOCH) << 22n).toString();

function ago(t: number) {
    const m = Math.floor((Date.now() - t) / 60000);
    if (m < 1) return "just now";
    if (m < 60) return `${m}m ago`;
    const h = Math.floor(m / 60);
    return h < 24 ? `${h}h ago` : `${Math.floor(h / 24)}d ago`;
}

function isWantedChannel(channel: any) {
    return channel?.type === DM || (channel?.type === GROUP_DM && settings.store.includeGroupDMs);
}

// pulls music links out of one message and adds them to the inbox; returns true if anything was new
function collect(message: any): boolean {
    if (!message?.content) return false;

    const me = UserStore.getCurrentUser()?.id;
    if (!me || message.author?.id === me || message.author?.bot) return false;

    const links: string[] = message.content.match(MUSIC_LINK) ?? [];
    const embedTitle = message.embeds?.[0]?.rawTitle ?? message.embeds?.[0]?.title;
    const sent = new Date(message.timestamp).getTime();
    let added = false;

    for (const url of links) {
        if (recs.some(r => r.url === url && r.fromId === message.author.id)) continue;
        recs.push({
            id: message.id,
            url,
            fromId: message.author.id,
            from: message.author.global_name ?? message.author.username,
            t: Number.isNaN(sent) ? Date.now() : sent,
            title: embedTitle ? String(embedTitle).slice(0, 80) : undefined,
            done: false
        });
        added = true;
    }
    return added;
}

function tidy() {
    recs.sort((a, b) => b.t - a.t);
    recs = recs.slice(0, settings.store.maxStored);
}

function onMessage({ message, optimistic }: any) {
    if (optimistic) return;
    if (!isWantedChannel(ChannelStore.getChannel(message?.channel_id))) return;
    if (collect(message)) {
        tidy();
        save();
    }
}

// embeds usually arrive a moment later, so grab the song title when they do
function onMessageUpdate({ message }: any) {
    const title = message?.embeds?.[0]?.rawTitle ?? message?.embeds?.[0]?.title;
    if (!title) return;
    let changed = false;
    for (const r of recs) {
        if (r.id === message.id && !r.title) {
            r.title = String(title).slice(0, 80);
            changed = true;
        }
    }
    if (changed) save();
}

function wantedChannels(): any[] {
    const store = ChannelStore as any;
    const all: any[] = store.getSortedPrivateChannels?.() ?? Object.values(store.getMutablePrivateChannels?.() ?? {});
    return all.filter(isWantedChannel);
}

// Looks through your DMs for music links sent since the last time we were up to date.
async function catchUpNow(): Promise<{ added: number; ok: boolean; }> {
    if (catching) return { added: 0, ok: true };
    catching = true;

    const startedAt = Date.now();
    const since = lastSeen ?? startedAt;
    let added = 0;
    let ok = true;

    try {
        const channels = wantedChannels()
            // skip conversations that haven't had a message since we were last up to date
            .filter(c => !c.lastMessageId || idTime(c.lastMessageId) > since)
            .sort((a, b) => (BigInt(b.lastMessageId ?? "0") > BigInt(a.lastMessageId ?? "0") ? 1 : -1))
            .slice(0, settings.store.maxChannels);

        for (const channel of channels) {
            let after = timeToId(since);

            for (let page = 0; page < 3; page++) {
                const res = await RestAPI.get({
                    url: `/channels/${channel.id}/messages`,
                    query: { limit: 100, after }
                });
                const messages: any[] = res.body ?? [];
                for (const m of messages) if (collect(m)) added++;
                if (messages.length < 100) break;
                after = messages.reduce((max, m) => (BigInt(m.id) > BigInt(max) ? m.id : max), after);
            }
            await sleep(400); // be gentle with rate limits
        }
    } catch (err) {
        // don't move lastSeen forward, so the next attempt covers the same gap
        ok = false;
        console.error("[Song recs inbox] catch-up failed", err);
    } finally {
        catching = false;
    }

    if (added) {
        tidy();
        await save();
        if (settings.store.toastOnCatchUp) {
            showToast({
                text: `Song recs inbox: caught up on ${added} new recommendation${added === 1 ? "" : "s"}.`,
                variant: "success"
            });
        }
    }

    if (ok) {
        lastSeen = startedAt;
        caughtUp = true;
        await saveLastSeen();
    }
    return { added, ok };
}

function onConnected() {
    if (!settings.store.catchUp) {
        caughtUp = true;
        return;
    }
    // give Discord a moment to finish loading its DM list
    clearTimeout(startTimeout);
    startTimeout = setTimeout(catchUpNow, 3000);
}

function onDisconnected() {
    // freeze lastSeen while offline so anything sent in the meantime gets picked up later
    caughtUp = false;
}

export default definePlugin({
    name: "Song recs inbox",
    description: "Collects music links friends send you in DMs into a private inbox, including ones sent while Discord was closed. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Media", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "recs",
            description: "Show songs friends have sent you.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "show",
                description: "Which recommendations to show.",
                type: ApplicationCommandOptionType.STRING,
                choices: [
                    { name: "unlistened", label: "unlistened", value: "new" },
                    { name: "all", label: "all", value: "all" }
                ]
            }],
            execute(opts, ctx) {
                const all = findOption<string>(opts, "show", "new") === "all";
                const list = recs.filter(r => all || !r.done).slice(0, 15);
                if (!list.length) {
                    return sendBotMessage(ctx.channel.id, { content: "Your inbox is empty. Music links friends send you in DMs show up here." });
                }
                const lines = list.map((r, i) =>
                    `${i + 1}. ${r.done ? "~~" : ""}${r.title ?? "Link"}${r.done ? "~~" : ""} - from **${r.from}** (${ago(r.t)})\n<${r.url}>`);
                sendBotMessage(ctx.channel.id, { content: `**Song recs inbox**\n${lines.join("\n")}\n\nMark one as heard with /recsdone.` });
            }
        },
        {
            name: "recscatchup",
            description: "Check your DMs now for song recommendations you missed.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const { added, ok } = await catchUpNow();
                sendBotMessage(ctx.channel.id, {
                    content: !ok
                        ? "Couldn't finish checking your DMs (probably rate limited). Try again in a minute."
                        : added
                            ? `Found ${added} new recommendation${added === 1 ? "" : "s"}. Use /recs to see them.`
                            : "You're all caught up. No new recommendations."
                });
            }
        },
        {
            name: "recsdone",
            description: "Mark a recommendation from /recs as listened.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "number",
                description: "Its number in the unlistened list.",
                type: ApplicationCommandOptionType.INTEGER,
                required: true
            }],
            async execute(opts, ctx) {
                const n = findOption<number>(opts, "number", 0);
                const target = recs.filter(r => !r.done)[n - 1];
                if (!target) return sendBotMessage(ctx.channel.id, { content: "No unlistened recommendation with that number." });
                target.done = true;
                await save();
                sendBotMessage(ctx.channel.id, { content: `Marked **${target.title ?? "that song"}** from ${target.from} as listened.` });
            }
        },
        {
            name: "recsclear",
            description: "Delete everything in your song recs inbox.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                recs = [];
                await DataStore.del(STORE_KEY);
                sendBotMessage(ctx.channel.id, { content: "Song recs inbox cleared." });
            }
        }
    ],

    async start() {
        recs = (await DataStore.get<Rec[]>(STORE_KEY)) ?? [];
        lastSeen = (await DataStore.get<number>(LAST_SEEN_KEY)) ?? null;

        if (lastSeen === null) {
            lastSeen = Date.now() - settings.store.firstRunBackfillDays * DAY;
            await saveLastSeen();
        }

        FluxDispatcher.subscribe("MESSAGE_CREATE", onMessage);
        FluxDispatcher.subscribe("MESSAGE_UPDATE", onMessageUpdate);
        FluxDispatcher.subscribe("CONNECTION_OPEN", onConnected);
        FluxDispatcher.subscribe("CONNECTION_RESUMED", onConnected);
        FluxDispatcher.subscribe("CONNECTION_CLOSED", onDisconnected);

        // remember how recent our data is, so the next launch knows how far back to look
        heartbeat = setInterval(() => {
            if (!caughtUp) return;
            lastSeen = Date.now();
            saveLastSeen();
        }, HEARTBEAT_MS);

        onConnected();
    },

    stop() {
        FluxDispatcher.unsubscribe("MESSAGE_CREATE", onMessage);
        FluxDispatcher.unsubscribe("MESSAGE_UPDATE", onMessageUpdate);
        FluxDispatcher.unsubscribe("CONNECTION_OPEN", onConnected);
        FluxDispatcher.unsubscribe("CONNECTION_RESUMED", onConnected);
        FluxDispatcher.unsubscribe("CONNECTION_CLOSED", onDisconnected);
        clearInterval(heartbeat);
        clearTimeout(startTimeout);
        if (caughtUp) {
            lastSeen = Date.now();
            saveLastSeen();
        }
    }
});
