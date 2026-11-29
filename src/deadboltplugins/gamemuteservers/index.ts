/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { findByPropsLazy, findStoreLazy } from "@webpack";
import { GuildStore, PresenceStore, UserStore } from "@webpack/common";

const GuildNotifications = findByPropsLazy("updateGuildNotificationSettings");
const UserGuildSettingsStore = findStoreLazy("UserGuildSettingsStore");

const PRESETS_KEY = "Deadbolt_GameMute_Presets";
const MUTED_KEY = "Deadbolt_GameMute_MutedByUs";
const POLL_MS = 10000;
const PLAYING = 0; // Discord activity type for "Playing ..."

const settings = definePluginSettings({
    unmuteWhenDone: {
        type: OptionType.BOOLEAN,
        description: "Unmute the servers this plugin muted once you stop playing.",
        default: true
    },
    actionDelay: {
        type: OptionType.SLIDER,
        description: "Delay between muting or unmuting each server (ms). Higher is safer against rate limits.",
        markers: [250, 500, 750, 1000, 1500],
        default: 500
    }
});

// game name (lowercase) -> server ids to mute while you play it
let presets: Record<string, string[]> = {};
// servers that this plugin muted (so we never unmute something you muted yourself)
let mutedByUs: string[] = [];
let timer: ReturnType<typeof setInterval> | undefined;
let busy = false;

const sleep = (ms: number) => new Promise(r => setTimeout(r, ms));
const keyOf = (game: string) => game.trim().toLowerCase();
const savePresets = () => DataStore.set(PRESETS_KEY, presets);
const saveMuted = () => DataStore.set(MUTED_KEY, mutedByUs);

function getGames() {
    const me = UserStore.getCurrentUser()?.id;
    if (!me) return [];
    return PresenceStore.getActivities(me)
        .filter(a => a.type === PLAYING && a.name)
        .map(a => keyOf(a.name));
}

async function setMuted(guildId: string, muted: boolean) {
    try {
        await GuildNotifications.updateGuildNotificationSettings(guildId, { muted });
    } catch (err) {
        console.error("[Game mute presets] failed to update", guildId, err);
    }
    await sleep(settings.store.actionDelay);
}

async function tick() {
    if (busy) return;
    busy = true;
    try {
        // every server that should be muted right now
        const wanted = new Set(getGames().flatMap(g => presets[g] ?? []));

        for (const id of wanted) {
            if (mutedByUs.includes(id) || UserGuildSettingsStore.isMuted(id)) continue;
            await setMuted(id, true);
            mutedByUs.push(id);
            await saveMuted();
        }

        if (settings.store.unmuteWhenDone) {
            for (const id of [...mutedByUs]) {
                if (wanted.has(id)) continue;
                await setMuted(id, false);
                mutedByUs = mutedByUs.filter(x => x !== id);
                await saveMuted();
            }
        }
    } finally {
        busy = false;
    }
}

function serverName(id: string) {
    return GuildStore.getGuild(id)?.name ?? id;
}

export default definePlugin({
    name: "Game mute presets",
    description: "Automatically mutes chosen servers while you play a specific game, then unmutes them after. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Activity", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "gamemuteadd",
            description: "Mute the current server whenever you play a game.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "game",
                description: "Game name exactly as it shows in your status.",
                type: ApplicationCommandOptionType.STRING,
                required: true
            }],
            async execute(opts, ctx) {
                const game = findOption(opts, "game", "");
                if (!ctx.guild?.id) {
                    return sendBotMessage(ctx.channel.id, { content: "Run this inside the server you want muted." });
                }
                const key = keyOf(game);
                const list = presets[key] ?? [];
                if (!list.includes(ctx.guild.id)) list.push(ctx.guild.id);
                presets[key] = list;
                await savePresets();
                sendBotMessage(ctx.channel.id, { content: `**${ctx.guild.name ?? "This server"}** will be muted while you play **${game}**.` });
            }
        },
        {
            name: "gamemuteremove",
            description: "Remove a game's mute preset.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "game",
                description: "Game name to clear.",
                type: ApplicationCommandOptionType.STRING,
                required: true
            }],
            async execute(opts, ctx) {
                const game = findOption(opts, "game", "");
                const existed = delete presets[keyOf(game)];
                await savePresets();
                sendBotMessage(ctx.channel.id, { content: existed ? `Removed the preset for **${game}**.` : `No preset found for **${game}**.` });
            }
        },
        {
            name: "gamemutelist",
            description: "Show your game mute presets.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const lines = Object.entries(presets).map(([game, ids]) => `**${game}**: ${ids.map(serverName).join(", ")}`);
                sendBotMessage(ctx.channel.id, { content: lines.length ? lines.join("\n") : "No presets yet. Use /gamemuteadd inside a server." });
            }
        }
    ],

    async start() {
        presets = (await DataStore.get<Record<string, string[]>>(PRESETS_KEY)) ?? {};
        mutedByUs = (await DataStore.get<string[]>(MUTED_KEY)) ?? [];
        timer = setInterval(tick, POLL_MS);
        tick();
    },

    async stop() {
        clearInterval(timer);
        if (!settings.store.unmuteWhenDone) return;
        // put things back how you had them
        for (const id of [...mutedByUs]) await setMuted(id, false);
        mutedByUs = [];
        await saveMuted();
    }
});
