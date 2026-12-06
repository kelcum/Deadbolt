/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Vendicated and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { findByPropsLazy } from "@webpack";
import { FluxDispatcher, GuildMemberStore, GuildStore, showToast, UserGuildSettingsStore, UserStore } from "@webpack/common";

const { updateGuildNotificationSettings } = findByPropsLazy("updateGuildNotificationSettings");

const STATE_KEY = "Deadbolt_PingBudget_State";
const EXEMPT_KEY = "Deadbolt_PingBudget_Exempt";
const CHECK_MS = 30000;
const HOUR = 60 * 60 * 1000;
const MAX_HELD = 50;

const settings = definePluginSettings({
    maxPingsPerHour: {
        type: OptionType.SLIDER,
        description: "How many pings a server can send you in an hour before it gets quieted.",
        markers: [3, 5, 10, 20, 30],
        default: 10
    },
    quietMinutes: {
        type: OptionType.SLIDER,
        description: "How long a server stays quiet once it goes over budget.",
        markers: [15, 30, 60, 120],
        default: 60
    }
});

interface Held {
    guildId: string;
    channelId: string;
    messageId: string;
    author: string;
    snippet: string;
    t: number;
}

interface State {
    quietUntil: Record<string, number>;
    held: Held[];
}

interface IncomingMessage {
    id: string;
    channel_id: string;
    guild_id?: string;
    content?: string;
    mention_everyone?: boolean;
    mention_roles?: string[];
    mentions?: { id: string; }[];
    author?: { id: string; username: string; global_name?: string | null; bot?: boolean; };
    referenced_message?: { author?: { id: string; }; } | null;
}

let state: State = { quietUntil: {}, held: [] };
let exempt: string[] = [];
const hits = new Map<string, number[]>();
let timer: ReturnType<typeof setInterval> | undefined;
let busy = false;

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const saveState = () => DataStore.set(STATE_KEY, state);

function isPing(message: IncomingMessage, guildId: string) {
    const me = UserStore.getCurrentUser().id;
    if (message.mention_everyone) return true;
    if (message.mentions?.some(user => user.id === me)) return true;
    if (message.referenced_message?.author?.id === me) return true;

    const roles = GuildMemberStore.getSelfMember(guildId)?.roles ?? [];
    return !!message.mention_roles?.some(role => roles.includes(role));
}

async function quiet(guildId: string) {
    state.quietUntil[guildId] = Date.now() + settings.store.quietMinutes * 60 * 1000;
    await saveState();
    updateGuildNotificationSettings(guildId, { muted: true });
}

function onMessage({ optimistic, message }: { optimistic?: boolean; message?: IncomingMessage; }) {
    if (optimistic || !message?.guild_id || message.author?.bot) return;

    const guildId = message.guild_id;
    if (message.author?.id === UserStore.getCurrentUser().id) return;
    if (exempt.includes(guildId)) return;
    if (!isPing(message, guildId)) return;

    if (guildId in state.quietUntil) {
        state.held.unshift({
            guildId,
            channelId: message.channel_id,
            messageId: message.id,
            author: message.author?.global_name ?? message.author?.username ?? "Someone",
            snippet: (message.content ?? "").replace(/\s+/g, " ").slice(0, 80),
            t: Date.now()
        });
        state.held = state.held.slice(0, MAX_HELD * 5);
        saveState();
        return;
    }

    if (UserGuildSettingsStore.isMuted(guildId)) return;

    const now = Date.now();
    const recent = (hits.get(guildId) ?? []).filter(t => now - t < HOUR);
    recent.push(now);
    hits.set(guildId, recent);

    if (recent.length > settings.store.maxPingsPerHour) {
        hits.delete(guildId);
        quiet(guildId);
        showToast({ text: `${GuildStore.getGuild(guildId)?.name ?? "A server"} went over your ping budget and is quiet for ${settings.store.quietMinutes} minutes.`, variant: "default" });
    }
}

async function release() {
    if (busy) return;
    busy = true;
    try {
        const now = Date.now();
        for (const [guildId, until] of Object.entries(state.quietUntil)) {
            if (until > now) continue;

            updateGuildNotificationSettings(guildId, { muted: false });
            delete state.quietUntil[guildId];
            await saveState();

            const count = state.held.filter(h => h.guildId === guildId).length;
            if (count) {
                showToast({ text: `${GuildStore.getGuild(guildId)?.name ?? "A server"} is back. ${count} ping${count === 1 ? " was" : "s were"} held back, see /pingdigest.`, variant: "default" });
            }
            await sleep(500);
        }
    } finally {
        busy = false;
    }
}

function digest() {
    if (!state.held.length) return "No pings are being held back.";

    const byGuild = new Map<string, Held[]>();
    for (const item of state.held) byGuild.set(item.guildId, [...(byGuild.get(item.guildId) ?? []), item]);

    const sections = [...byGuild.entries()].map(([guildId, items]) => {
        const lines = items.slice(0, 8).map(h => `- **${h.author}**: ${h.snippet || "(no text)"} <https://discord.com/channels/${h.guildId}/${h.channelId}/${h.messageId}>`);
        const more = items.length > 8 ? [`...and ${items.length - 8} more`] : [];
        return [`**${GuildStore.getGuild(guildId)?.name ?? "Server"}** (${items.length})`, ...lines, ...more].join("\n");
    });
    return `**Held-back pings**\n${sections.join("\n\n")}`;
}

export default definePlugin({
    name: "Notification budget",
    description: "Gives each server a limit on pings per hour. Past it, the server goes quiet for a while and you get one summary. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Notifications", "Servers"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "pingdigest",
            description: "Read the pings that were held back, then clear them.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                sendBotMessage(ctx.channel.id, { content: digest() });
                state.held = state.held.filter(h => h.guildId in state.quietUntil);
                await saveState();
            }
        },
        {
            name: "pingbudgetexempt",
            description: "Turn the ping budget off or on for the server you're in.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                if (!ctx.guild) return sendBotMessage(ctx.channel.id, { content: "Run this inside a server." });

                const { id } = ctx.guild;
                const wasExempt = exempt.includes(id);
                exempt = wasExempt ? exempt.filter(x => x !== id) : [...exempt, id];
                await DataStore.set(EXEMPT_KEY, exempt);
                sendBotMessage(ctx.channel.id, { content: wasExempt ? "This server is on your ping budget again." : "This server is no longer limited by your ping budget." });
            }
        }
    ],

    async start() {
        state = (await DataStore.get<State>(STATE_KEY)) ?? { quietUntil: {}, held: [] };
        exempt = (await DataStore.get<string[]>(EXEMPT_KEY)) ?? [];
        FluxDispatcher.subscribe("MESSAGE_CREATE", onMessage);
        timer = setInterval(release, CHECK_MS);
        release();
    },

    stop() {
        FluxDispatcher.unsubscribe("MESSAGE_CREATE", onMessage);
        clearInterval(timer);
    }
});
