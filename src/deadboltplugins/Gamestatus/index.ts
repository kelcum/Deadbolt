/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { findStoreLazy } from "@webpack";
import { PresenceStore, RestAPI, UserStore } from "@webpack/common";

const UserSettingsProtoStore = findStoreLazy("UserSettingsProtoStore");

const PRESETS_KEY = "Deadbolt_GameStatus_Presets";
const STATE_KEY = "Deadbolt_GameStatus_State";
const POLL_MS = 10000;
const PLAYING = 0; // Discord activity type for "Playing ..."

const settings = definePluginSettings({
    restorePrevious: {
        type: OptionType.BOOLEAN,
        description: "Put your old custom status back when you stop playing. If off, the status is just cleared.",
        default: true
    },
    expireAfterHours: {
        type: OptionType.SLIDER,
        description: "Safety net: the game status clears itself after this many hours even if something goes wrong.",
        markers: [1, 2, 4, 8, 12],
        default: 8
    }
});

interface Status {
    text: string;
    emoji?: string | null;
}

interface State {
    game: string | null;       // game whose status is currently applied
    previous: Status | null;   // what your status was before we changed it
}

// game name (lowercase) -> status to show while playing it
let presets: Record<string, Status> = {};
let state: State = { game: null, previous: null };
let timer: ReturnType<typeof setInterval> | undefined;
let busy = false;

const keyOf = (game: string) => game.trim().toLowerCase();
const saveState = () => DataStore.set(STATE_KEY, state);

function getGames() {
    const me = UserStore.getCurrentUser()?.id;
    if (!me) return [];
    return PresenceStore.getActivities(me)
        .filter(a => a.type === PLAYING && a.name)
        .map(a => keyOf(a.name));
}

function readCurrentStatus(): Status | null {
    try {
        const cs = UserSettingsProtoStore.settings?.status?.customStatus;
        if (cs?.text || cs?.emojiName) return { text: cs.text ?? "", emoji: cs.emojiName || null };
    } catch { }
    return null;
}

function pushStatus(status: Status | null, expireHours?: number) {
    return RestAPI.patch({
        url: "/users/@me/settings",
        body: {
            custom_status: status && {
                text: status.text,
                emoji_name: status.emoji ?? null,
                expires_at: expireHours ? new Date(Date.now() + expireHours * 3600000).toISOString() : null
            }
        }
    });
}

async function tick() {
    if (busy) return;
    busy = true;
    try {
        const playing = getGames().find(g => presets[g]) ?? null;

        if (playing && state.game !== playing) {
            // don't remember our own game status as the "previous" one
            if (state.game === null) state.previous = readCurrentStatus();
            await pushStatus(presets[playing], settings.store.expireAfterHours);
            state.game = playing;
            await saveState();
        } else if (!playing && state.game !== null) {
            await pushStatus(settings.store.restorePrevious ? state.previous : null);
            state = { game: null, previous: null };
            await saveState();
        }
    } catch (err) {
        console.error("[Game-aware status] failed to update status", err);
    } finally {
        busy = false;
    }
}

export default definePlugin({
    name: "Game-aware status",
    description: "Switches your custom status automatically while you play chosen games, then puts it back. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Activity", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "gamestatusset",
            description: "Set the status to show while you play a game.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                { name: "game", description: "Game name exactly as it shows in your status.", type: ApplicationCommandOptionType.STRING, required: true },
                { name: "text", description: "Status text, e.g. grinding ranked.", type: ApplicationCommandOptionType.STRING, required: true },
                { name: "emoji", description: "Optional unicode emoji, e.g. 🎮", type: ApplicationCommandOptionType.STRING }
            ],
            async execute(opts, ctx) {
                const game = findOption(opts, "game", "");
                const text = findOption(opts, "text", "").slice(0, 128);
                const emoji = findOption<string>(opts, "emoji") || null;
                presets[keyOf(game)] = { text, emoji };
                await DataStore.set(PRESETS_KEY, presets);
                sendBotMessage(ctx.channel.id, { content: `While you play **${game}**, your status will be: ${emoji ?? ""} ${text}` });
            }
        },
        {
            name: "gamestatusremove",
            description: "Remove a game's status preset.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{ name: "game", description: "Game name to clear.", type: ApplicationCommandOptionType.STRING, required: true }],
            async execute(opts, ctx) {
                const game = findOption(opts, "game", "");
                const existed = delete presets[keyOf(game)];
                await DataStore.set(PRESETS_KEY, presets);
                sendBotMessage(ctx.channel.id, { content: existed ? `Removed the status for **${game}**.` : `No status found for **${game}**.` });
            }
        },
        {
            name: "gamestatuslist",
            description: "Show your game status presets.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const lines = Object.entries(presets).map(([game, s]) => `**${game}**: ${s.emoji ?? ""} ${s.text}`);
                sendBotMessage(ctx.channel.id, { content: lines.length ? lines.join("\n") : "No presets yet. Use /gamestatusset to add one." });
            }
        }
    ],

    async start() {
        presets = (await DataStore.get<Record<string, Status>>(PRESETS_KEY)) ?? {};
        state = (await DataStore.get<State>(STATE_KEY)) ?? { game: null, previous: null };
        timer = setInterval(tick, POLL_MS);
        tick();
    },

    async stop() {
        clearInterval(timer);
        if (state.game === null) return;
        try {
            await pushStatus(settings.store.restorePrevious ? state.previous : null);
        } catch (err) {
            console.error("[Game-aware status] failed to restore status", err);
        }
        state = { game: null, previous: null };
        await saveState();
    }
});
