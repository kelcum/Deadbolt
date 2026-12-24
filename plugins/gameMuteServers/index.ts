import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { GuildStore, PresenceStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin, { OptionType } from "@utils/types";

import { isGuildMuted, setGuildMuted } from "../shared/guildMute";

const PRESETS_KEY = "Deadbolt_GameMute_Presets";
const MUTED_KEY = "Deadbolt_GameMute_MutedByUs";
const PLAYING = 0;

migratePluginSettings("GameMuteServers", "Game mute presets");

const settings = definePluginSettings({
    unmuteWhenDone: {
        type: OptionType.BOOLEAN,
        description: "Unmute the servers this plugin muted once you stop playing.",
        default: true,
    },
    actionDelay: {
        type: OptionType.SLIDER,
        description: "Delay between muting or unmuting each server (ms). Higher is safer against rate limits.",
        markers: [250, 500, 750, 1000, 1500],
        default: 500,
    },
});

let presets: Record<string, string[]> = {};
let mutedByUs: string[] = [];
const leftAlone = new Set<string>();
let timer: ReturnType<typeof setInterval> | undefined;
let busy = false;

const keyOf = (game: string) => game.trim().toLowerCase();

const gameOption = (description: string) => [{ name: "game", description, type: ApplicationCommandOptionType.STRING, required: true }];

async function setMuted(guildId: string, muted: boolean) {
    await setGuildMuted(guildId, muted);
    mutedByUs = muted ? [...mutedByUs, guildId] : mutedByUs.filter(id => id !== guildId);
    await DataStore.set(MUTED_KEY, mutedByUs);
    await new Promise(resolve => setTimeout(resolve, settings.store.actionDelay));
}

async function unmute(id: string) {
    if (!GuildStore.getGuild(id)) return;
    await setMuted(id, false).catch(error => log.error("[GameMuteServers] Could not unmute a server.", error));
}

async function tick() {
    if (busy) return;
    busy = true;
    try {
        const wanted = new Set(PresenceStore.getStatus().activities.filter(a => a.type === PLAYING && a.name).flatMap(a => presets[keyOf(a.name)] ?? []));
        for (const id of leftAlone) if (!wanted.has(id)) leftAlone.delete(id);
        for (const id of wanted) {
            if (mutedByUs.includes(id) || leftAlone.has(id)) continue;
            try {
                if (await isGuildMuted(id)) leftAlone.add(id);
                else await setMuted(id, true);
            } catch (error) {
                leftAlone.add(id);
                log.error("[GameMuteServers] Could not mute a server.", error);
            }
        }
        if (!settings.store.unmuteWhenDone) return;
        for (const id of mutedByUs.filter(id => !wanted.has(id))) await unmute(id);
    } finally {
        busy = false;
    }
}

definePlugin({
    name: "GameMuteServers",
    description: "Automatically mutes chosen servers while you play a specific game, then unmutes them after. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Activity", "Utility"],
    settings,

    commands: [
        {
            name: "gamemuteadd",
            description: "Mute the current server whenever you play a game.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: gameOption("Game name exactly as it shows in your status."),
            async execute(args, ctx) {
                const game = findOption(args, "game", "");
                if (!ctx.guild) {
                    sendBotMessage(ctx.channel.id, { content: "Run this inside the server you want muted." });
                    return;
                }
                const key = keyOf(game);
                presets[key] = [...new Set([...presets[key] ?? [], ctx.guild.id])];
                await DataStore.set(PRESETS_KEY, presets);
                sendBotMessage(ctx.channel.id, { content: `**${ctx.guild.name}** will be muted while you play **${game}**.` });
            },
        },
        {
            name: "gamemuteremove",
            description: "Remove a game's mute preset.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: gameOption("Game name to clear."),
            async execute(args, ctx) {
                const game = findOption(args, "game", "");
                const existed = keyOf(game) in presets;
                delete presets[keyOf(game)];
                await DataStore.set(PRESETS_KEY, presets);
                sendBotMessage(ctx.channel.id, { content: existed ? `Removed the preset for **${game}**.` : `No preset found for **${game}**.` });
            },
        },
        {
            name: "gamemutelist",
            description: "Show your game mute presets.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const lines = Object.entries(presets).map(([game, ids]) => `**${game}**: ${ids.map(id => GuildStore.getGuild(id)?.name ?? id).join(", ")}`);
                sendBotMessage(ctx.channel.id, { content: lines.join("\n") || "No presets yet. Use /gamemuteadd inside a server." });
            },
        },
    ],

    async start() {
        presets = (await DataStore.get<typeof presets>(PRESETS_KEY)) ?? {};
        mutedByUs = (await DataStore.get<string[]>(MUTED_KEY)) ?? [];
        timer = setInterval(tick, 10_000);
        tick();
    },

    async stop() {
        clearInterval(timer);
        leftAlone.clear();
        if (!settings.store.unmuteWhenDone) return;
        for (const id of mutedByUs) await unmute(id);
    },
});
