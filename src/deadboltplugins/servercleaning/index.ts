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
import { FluxDispatcher, GuildStore, SelectedGuildStore, UserGuildSettingsStore, UserStore } from "@webpack/common";

const { updateGuildNotificationSettings } = findByPropsLazy("updateGuildNotificationSettings");

const STORE_KEY = "Deadbolt_SpringCleaning";
const DAY = 24 * 60 * 60 * 1000;
const FLUSH_MS = 30000;

const settings = definePluginSettings({
    staleDays: {
        type: OptionType.SLIDER,
        description: "Days without opening or posting in a server before it counts as quiet.",
        markers: [30, 60, 90, 180, 365],
        default: 90
    },
    ignoreOwned: {
        type: OptionType.BOOLEAN,
        description: "Never flag servers you own.",
        default: true
    },
    hideMuted: {
        type: OptionType.BOOLEAN,
        description: "Don't flag servers you've already muted.",
        default: true
    }
});

interface Seen {
    viewed?: number;
    posted?: number;
}

interface Data {
    trackedSince: number;
    seen: Record<string, Seen>;
    keep: string[];
}

interface ChannelSelect {
    guildId?: string | null;
}

interface MessageCreate {
    optimistic?: boolean;
    message?: { guild_id?: string; author?: { id: string; }; };
}

let data: Data = { trackedSince: Date.now(), seen: {}, keep: [] };
let dirty = false;
let flushTimer: ReturnType<typeof setInterval> | undefined;

const sleep = (ms: number) => new Promise(r => setTimeout(r, ms));

async function flush() {
    if (!dirty) return;
    dirty = false;
    await DataStore.set(STORE_KEY, data);
}

function mark(guildId: string | null | undefined, kind: keyof Seen) {
    if (!guildId || guildId === "@me") return;
    const entry = data.seen[guildId] ?? {};
    entry[kind] = Date.now();
    data.seen[guildId] = entry;
    dirty = true;
}

function onChannelSelect({ guildId }: ChannelSelect) {
    mark(guildId, "viewed");
}

function onMessage({ optimistic, message }: MessageCreate) {
    if (optimistic || !message?.guild_id) return;
    if (message.author?.id === UserStore.getCurrentUser().id) mark(message.guild_id, "posted");
}

function lastActive(guildId: string) {
    const entry = data.seen[guildId];
    return Math.max(entry?.viewed ?? 0, entry?.posted ?? 0, data.trackedSince);
}

function ago(t: number) {
    const days = Math.floor((Date.now() - t) / DAY);
    if (days < 60) return `${days} day${days === 1 ? "" : "s"}`;
    return `${Math.floor(days / 30)} months`;
}

// every server that isn't protected, ignored or muted, quietest first
function candidates() {
    const me = UserStore.getCurrentUser().id;
    const { ignoreOwned, hideMuted } = settings.store;

    return GuildStore.getGuildsArray()
        .filter(g => !data.keep.includes(g.id)
            && !(ignoreOwned && g.ownerId === me)
            && !(hideMuted && UserGuildSettingsStore.isMuted(g.id)))
        .map(g => ({ id: g.id, name: g.name, since: lastActive(g.id), visited: !!(data.seen[g.id]?.viewed || data.seen[g.id]?.posted) }))
        .sort((a, b) => a.since - b.since);
}

function staleServers() {
    const cutoff = Date.now() - settings.store.staleDays * DAY;
    return candidates().filter(s => s.since <= cutoff);
}

function describe(s: { name: string; since: number; visited: boolean; }) {
    return `**${s.name.slice(0, 40)}** - ${s.visited ? `last active ${ago(s.since)} ago` : `no visits since tracking began ${ago(s.since)} ago`}`;
}

export default definePlugin({
    name: "Server spring cleaning",
    description: "Shows servers you haven't opened or posted in for a long time and lets you mute them in one go. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Servers", "Organisation"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "springclean",
            description: "Show servers you haven't used in a long time.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const { staleDays } = settings.store;
                const trackedDays = Math.floor((Date.now() - data.trackedSince) / DAY);
                const stale = staleServers();

                const lines = stale.length
                    ? [`**${stale.length} server${stale.length === 1 ? "" : "s"} quiet for ${staleDays}+ days**`, ...stale.slice(0, 15).map(s => `🧹 ${describe(s)}`)]
                    : [
                        `No servers have been quiet for ${staleDays}+ days yet. I've only been watching for ${trackedDays} day${trackedDays === 1 ? "" : "s"}, so this fills in over time.`,
                        "**Quietest right now**",
                        ...candidates().slice(0, 5).map(describe)
                    ];

                sendBotMessage(ctx.channel.id, {
                    content: [
                        ...lines,
                        "",
                        "Use /springcleanmute to mute the quiet ones, or /springcleankeep inside a server to protect it. Leaving a server is always your call."
                    ].join("\n")
                });
            }
        },
        {
            name: "springcleanmute",
            description: "Mute every quiet server from /springclean.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const stale = staleServers();
                if (!stale.length) return sendBotMessage(ctx.channel.id, { content: "Nothing to mute right now." });
                if (!confirm(`Mute ${stale.length} quiet server${stale.length === 1 ? "" : "s"}?`)) return;

                for (const s of stale) {
                    updateGuildNotificationSettings(s.id, { muted: true });
                    await sleep(500); // be gentle with rate limits
                }
                sendBotMessage(ctx.channel.id, { content: `Muted ${stale.length} server${stale.length === 1 ? "" : "s"}. You can unmute them any time from the server menu.` });
            }
        },
        {
            name: "springcleankeep",
            description: "Never flag the server you run this in.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const id = ctx.guild?.id ?? SelectedGuildStore.getGuildId();
                if (!id) return sendBotMessage(ctx.channel.id, { content: "Run this inside the server you want to protect." });
                if (!data.keep.includes(id)) data.keep.push(id);
                dirty = true;
                flush();
                sendBotMessage(ctx.channel.id, { content: `**${GuildStore.getGuild(id).name}** will never be flagged.` });
            }
        },
        {
            name: "springcleanreset",
            description: "Delete all spring cleaning tracking and protected servers.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                data = { trackedSince: Date.now(), seen: {}, keep: [] };
                await DataStore.set(STORE_KEY, data);
                sendBotMessage(ctx.channel.id, { content: "Spring cleaning data cleared. Tracking starts fresh from now." });
            }
        }
    ],

    async start() {
        const saved = await DataStore.get<Data>(STORE_KEY);
        if (saved) data = saved;
        else {
            dirty = true;
            await flush();
        }

        mark(SelectedGuildStore.getGuildId(), "viewed");
        FluxDispatcher.subscribe("CHANNEL_SELECT", onChannelSelect);
        FluxDispatcher.subscribe("MESSAGE_CREATE", onMessage);
        flushTimer = setInterval(flush, FLUSH_MS);
    },

    async stop() {
        FluxDispatcher.unsubscribe("CHANNEL_SELECT", onChannelSelect);
        FluxDispatcher.unsubscribe("MESSAGE_CREATE", onMessage);
        clearInterval(flushTimer);
        await flush();
    }
});
