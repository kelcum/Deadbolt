import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

import { isGuildMuted, setGuildMuted } from "../shared/guildMute";

const STORE_KEY = "Deadbolt_SpringCleaning";
const DAY = 24 * 60 * 60 * 1000;
const FLUSH_MS = 30_000;
const LISTED = 15;

migratePluginSettings("ServerSpringCleaning", "Server spring cleaning");

const settings = definePluginSettings({
    staleDays: {
        type: OptionType.SLIDER,
        description: "Days without opening or posting in a server before it counts as quiet.",
        markers: [30, 60, 90, 180, 365],
        default: 90,
    },
    ignoreOwned: {
        type: OptionType.BOOLEAN,
        description: "Never flag servers you own.",
        default: true,
    },
    hideMuted: {
        type: OptionType.BOOLEAN,
        description: "Don't flag servers you've already muted.",
        default: true,
    },
});

interface Data {
    trackedSince: number;
    seen: Record<string, { viewed?: number; posted?: number; }>;
    keep: string[];
}

interface Server {
    id: string;
    name: string;
    since: number;
    visited: boolean;
}

const fresh = (): Data => ({ trackedSince: Date.now(), seen: {}, keep: [] });

let data = fresh();
let dirty = false;
const muted = new Set<string>();
let flushTimer: ReturnType<typeof setInterval> | undefined;

async function flush() {
    if (!dirty) return;
    dirty = false;
    await DataStore.set(STORE_KEY, data);
}

function mark(guildId: string | undefined, kind: "viewed" | "posted") {
    if (!guildId) return;
    data.seen[guildId] = { ...data.seen[guildId], [kind]: Date.now() };
    dirty = true;
}

function days(time: number) {
    const count = Math.floor((Date.now() - time) / DAY);
    return `${count} day${count === 1 ? "" : "s"}`;
}

function ago(time: number) {
    const months = Math.floor((Date.now() - time) / DAY / 30);
    return months < 2 ? days(time) : `${months} months`;
}

function candidates(): Server[] {
    const me = UserStore.getCurrentUser()?.id;
    return GuildStore.getGuilds()
        .filter(({ id, owner_id }) => !data.keep.includes(id) && !(settings.store.ignoreOwned && owner_id === me))
        .map(({ id, name }) => {
            const { viewed = 0, posted = 0 } = data.seen[id] ?? {};
            return { id, name, since: Math.max(viewed, posted, data.trackedSince), visited: !!(viewed || posted) };
        })
        .sort((a, b) => a.since - b.since);
}

async function unmuted(cutoff: number, limit = Infinity) {
    const stale: Server[] = [];
    for (const server of candidates()) {
        if (server.since > cutoff || stale.length === limit) break;
        if (!settings.store.hideMuted) stale.push(server);
        else if (muted.has(server.id)) continue;
        else {
            const isMuted = await isGuildMuted(server.id).catch(() => undefined);
            if (isMuted) muted.add(server.id);
            else if (isMuted === false) stale.push(server);
            await new Promise(resolve => setTimeout(resolve, 500));
        }
    }
    return stale;
}

const staleServers = () => unmuted(Date.now() - settings.store.staleDays * DAY);

const describe = ({ name, since, visited }: Server) => `**${name.slice(0, 40)}**: ${visited ? `last active ${ago(since)} ago` : `no visits since tracking began ${ago(since)} ago`}`;

const count = (servers: Server[]) => `${servers.length} server${servers.length === 1 ? "" : "s"}`;

definePlugin({
    name: "ServerSpringCleaning",
    description: "Shows servers you haven't opened or posted in for a long time and lets you mute them in one go. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Servers", "Organisation"],
    settings,

    commands: [
        {
            name: "springclean",
            description: "Show servers you haven't used in a long time.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const { staleDays } = settings.store;
                const stale = await staleServers();
                const lines = stale.length
                    ? [`**${count(stale)} quiet for ${staleDays}+ days**`, ...stale.slice(0, LISTED).map(server => `🧹 ${describe(server)}`)]
                    : [
                        `No servers have been quiet for ${staleDays}+ days yet. I've only been watching for ${days(data.trackedSince)}, so this fills in over time.`,
                        "**Quietest right now**",
                        ...(await unmuted(Infinity, 5)).map(describe),
                    ];
                sendBotMessage(ctx.channel.id, {
                    content: [...lines, "", "Use /springcleanmute to mute the quiet ones, or /springcleankeep inside a server to protect it. Leaving a server is always your call."].join("\n"),
                });
            },
        },
        {
            name: "springcleanmute",
            description: "Mute every quiet server from /springclean.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const stale = await staleServers();
                if (!stale.length) {
                    sendBotMessage(ctx.channel.id, { content: "Nothing to mute right now." });
                    return;
                }
                confirmAction({
                    title: "Mute quiet servers",
                    body: `Mute ${count(stale)}? You can unmute them any time from the server menu.`,
                    confirmText: "Mute",
                    async onConfirm() {
                        let muted = 0;
                        for (const { id } of stale) {
                            muted += await setGuildMuted(id, true).then(() => 1, () => 0);
                            await new Promise(resolve => setTimeout(resolve, 500));
                        }
                        sendBotMessage(ctx.channel.id, { content: `Muted ${muted} of ${count(stale)}. You can unmute them any time from the server menu.` });
                    },
                });
            },
        },
        {
            name: "springcleankeep",
            description: "Never flag the server you run this in.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                if (!ctx.guild) {
                    sendBotMessage(ctx.channel.id, { content: "Run this inside the server you want to protect." });
                    return;
                }
                data.keep = [...new Set([...data.keep, ctx.guild.id])];
                dirty = true;
                await flush();
                sendBotMessage(ctx.channel.id, { content: `**${ctx.guild.name}** will never be flagged.` });
            },
        },
        {
            name: "springcleanreset",
            description: "Delete all spring cleaning tracking and protected servers.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                data = fresh();
                await DataStore.set(STORE_KEY, data);
                sendBotMessage(ctx.channel.id, { content: "Spring cleaning data cleared. Tracking starts fresh from now." });
            },
        },
    ],

    gateway: {
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            mark(ChannelStore.getChannel(channelId)?.guild_id, "viewed");
        },
        MESSAGE_CREATE({ author, guild_id }: Record<string, any>) {
            if (author?.id === UserStore.getCurrentUser()?.id) mark(guild_id, "posted");
        },
        USER_GUILD_SETTINGS_UPDATE({ guild_id, muted: isMuted }: Record<string, any>) {
            if (isMuted === false) muted.delete(guild_id);
        },
    },

    async start() {
        const saved = await DataStore.get<Data>(STORE_KEY);
        if (saved) data = saved;
        else dirty = true;
        const channelId = SelectedChannelStore.getChannelId();
        if (channelId) mark(ChannelStore.getChannel(channelId)?.guild_id, "viewed");
        await flush();
        flushTimer = setInterval(flush, FLUSH_MS);
    },

    stop() {
        clearInterval(flushTimer);
        flush();
    },
});
