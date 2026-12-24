import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { GuildStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { isGuildMuted, setGuildMuted } from "../shared/guildMute";

const STATE_KEY = "Deadbolt_PingBudget_State";
const EXEMPT_KEY = "Deadbolt_PingBudget_Exempt";
const HOUR = 3_600_000;
const MAX_HELD = 250;

migratePluginSettings("NotificationBudget", "Notification budget");

const settings = definePluginSettings({
    maxPingsPerHour: {
        type: OptionType.SLIDER,
        description: "How many pings a server can send you in an hour before it gets quieted.",
        markers: [3, 5, 10, 20, 30],
        default: 10,
    },
    quietMinutes: {
        type: OptionType.SLIDER,
        description: "How long a server stays quiet once it goes over budget.",
        markers: [15, 30, 60, 120],
        default: 60,
    },
});

interface Held {
    guildId: string;
    channelId: string;
    messageId: string;
    author: string;
    snippet: string;
    t: number;
}

let state: { quietUntil: Record<string, number>; held: Held[]; } = { quietUntil: {}, held: [] };
let exempt: string[] = [];
const hits = new Map<string, number[]>();
let timer: ReturnType<typeof setInterval> | undefined;
let busy = false;

const saveState = () => DataStore.set(STATE_KEY, state);
const nameOf = (guildId: string) => GuildStore.getGuild(guildId)?.name ?? "A server";

function isPing(message: Record<string, any>, me: string) {
    if (message.mention_everyone || message.mentions?.some((user: any) => user.id === me) || message.referenced_message?.author?.id === me) return true;
    const roles: string[] = GuildStore.getGuild(message.guild_id)?.members?.find((m: any) => (m.user?.id ?? m.user_id) === me)?.roles ?? [];
    return !!message.mention_roles?.some((role: string) => roles.includes(role));
}

async function quiet(guildId: string) {
    if (await isGuildMuted(guildId)) return;
    await setGuildMuted(guildId, true);
    state.quietUntil[guildId] = Date.now() + settings.store.quietMinutes * 60_000;
    await saveState();
    showToast?.(`${nameOf(guildId)} went over your ping budget and is quiet for ${settings.store.quietMinutes} minutes.`);
}

function onMessage(message: Record<string, any>) {
    const guildId = message.guild_id;
    const me = UserStore.getCurrentUser()?.id;
    if (!guildId || !me || !message.author || message.author.bot || message.author.id === me || exempt.includes(guildId) || !isPing(message, me)) return;

    if (guildId in state.quietUntil) {
        state.held = [{
            guildId,
            channelId: message.channel_id,
            messageId: message.id,
            author: message.author.global_name ?? message.author.username,
            snippet: (message.content ?? "").replace(/\s+/g, " ").slice(0, 80),
            t: Date.now(),
        }, ...state.held].slice(0, MAX_HELD);
        saveState();
        return;
    }

    const now = Date.now();
    const recent = [...(hits.get(guildId) ?? []).filter(t => now - t < HOUR), now];
    hits.set(guildId, recent);
    if (recent.length <= settings.store.maxPingsPerHour) return;
    hits.delete(guildId);
    quiet(guildId).catch(error => log.error("[NotificationBudget] Could not mute a server.", error));
}

async function release() {
    if (busy) return;
    busy = true;
    try {
        for (const [guildId, until] of Object.entries(state.quietUntil)) {
            if (until > Date.now()) continue;
            if (GuildStore.getGuild(guildId)) {
                try {
                    await setGuildMuted(guildId, false);
                } catch (error) {
                    log.error("[NotificationBudget] Could not unmute a server.", error);
                    continue;
                }
            }
            delete state.quietUntil[guildId];
            await saveState();
            const count = state.held.filter(h => h.guildId === guildId).length;
            if (count) showToast?.(`${nameOf(guildId)} is back. ${count} ping${count === 1 ? " was" : "s were"} held back, see /pingdigest.`);
        }
    } finally {
        busy = false;
    }
}

function digest() {
    if (!state.held.length) return "No pings are being held back.";
    const sections = [...new Set(state.held.map(h => h.guildId))].map(guildId => {
        const items = state.held.filter(h => h.guildId === guildId);
        const lines = items.slice(0, 8).map(h => `- **${h.author}**: ${h.snippet || "(no text)"} <https://discord.com/channels/${h.guildId}/${h.channelId}/${h.messageId}>`);
        if (items.length > 8) lines.push(`...and ${items.length - 8} more`);
        return [`**${nameOf(guildId)}** (${items.length})`, ...lines].join("\n");
    });
    return `**Held-back pings**\n${sections.join("\n\n")}`;
}

definePlugin({
    name: "NotificationBudget",
    description: "Gives each server a limit on pings per hour. Past it, the server goes quiet for a while and you get one summary. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Notifications", "Servers"],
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
            },
        },
        {
            name: "pingbudgetexempt",
            description: "Turn the ping budget off or on for the server you're in.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                if (!ctx.guild) {
                    sendBotMessage(ctx.channel.id, { content: "Run this inside a server." });
                    return;
                }
                const { id } = ctx.guild;
                const wasExempt = exempt.includes(id);
                exempt = wasExempt ? exempt.filter(x => x !== id) : [...exempt, id];
                await DataStore.set(EXEMPT_KEY, exempt);
                if (!wasExempt && id in state.quietUntil) {
                    state.quietUntil[id] = 0;
                    release();
                }
                sendBotMessage(ctx.channel.id, { content: wasExempt ? "This server is on your ping budget again." : "This server is no longer limited by your ping budget." });
            },
        },
    ],

    gateway: {
        MESSAGE_CREATE: onMessage,
    },

    async start() {
        state = (await DataStore.get<typeof state>(STATE_KEY)) ?? state;
        exempt = (await DataStore.get<string[]>(EXEMPT_KEY)) ?? [];
        timer = setInterval(release, 30_000);
        release();
    },

    stop() {
        clearInterval(timer);
        hits.clear();
        for (const id in state.quietUntil) state.quietUntil[id] = 0;
        release();
    },
});
