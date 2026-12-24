import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { showToast } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { DISCORD_EPOCH, timestampFromSnowflake } from "../shared/snowflake";

const STORE_KEY = "Deadbolt_SongRecs";
const LAST_SEEN_KEY = "Deadbolt_SongRecs_LastSeen";
const DM = 1;
const GROUP_DM = 3;
const DAY = 24 * 60 * 60 * 1000;
const SAVE_MS = 60_000;
const CONNECT_DELAY_MS = 3000;
const PAGE_SIZE = 100;
const MAX_PAGES = 3;
const LISTED = 15;

const MUSIC_LINK = /https?:\/\/(?:open\.spotify\.com\/(?:intl-[a-z]+\/)?(?:track|album|playlist|artist|episode)\/[\w-]+|music\.apple\.com\/[^\s<>]+|(?:music\.|www\.|m\.)?youtube\.com\/(?:watch|playlist)\?[^\s<>]+|youtu\.be\/[^\s<>]+|[\w-]+\.bandcamp\.com\/[^\s<>]+|soundcloud\.com\/[^\s<>]+|tidal\.com\/[^\s<>]+|(?:www\.)?deezer\.com\/[^\s<>]+|song\.link\/[^\s<>]+)/gi;

migratePluginSettings("SongRecsInbox", "Song recs inbox");

const settings = definePluginSettings({
    includeGroupDMs: {
        type: OptionType.BOOLEAN,
        description: "Also collect music links from group DMs.",
        default: false,
    },
    maxStored: {
        type: OptionType.SLIDER,
        description: "Maximum recommendations to keep.",
        markers: [25, 50, 100, 200],
        default: 100,
    },
    catchUp: {
        type: OptionType.BOOLEAN,
        description: "When Discord opens or reconnects, check your DMs for music links you missed while it was closed.",
        default: true,
    },
    firstRunBackfillDays: {
        type: OptionType.SLIDER,
        description: "The very first time, how many days back to look for missed recommendations (0 = start from now).",
        markers: [0, 1, 3, 7, 14],
        default: 3,
    },
    maxChannels: {
        type: OptionType.SLIDER,
        description: "Most DM conversations to check per catch-up. Lower is gentler on Discord's rate limits.",
        markers: [10, 25, 50, 100],
        default: 50,
    },
    toastOnCatchUp: {
        type: OptionType.BOOLEAN,
        description: "Show a popup when catching up finds new recommendations.",
        default: true,
    },
});

interface Rec {
    id: string;
    url: string;
    fromId: string;
    from: string;
    t: number;
    title?: string;
    done: boolean;
}

let recs: Rec[] = [];
let lastSeen = 0;
let caughtUp = false;
let catching = false;
let saveTimer: ReturnType<typeof setInterval> | undefined;
let connectTimer: ReturnType<typeof setTimeout> | undefined;

const saveLastSeen = () => DataStore.set(LAST_SEEN_KEY, lastSeen);
const snowflakeAt = (ms: number) => (BigInt(ms) - DISCORD_EPOCH << 22n).toString();
const embedTitle = ({ embeds }: Record<string, any>): string | undefined => embeds?.[0]?.title?.slice(0, 80);
const isWanted = (channel?: Record<string, any>) => channel?.type === DM || (channel?.type === GROUP_DM && settings.store.includeGroupDMs);

function collect(message: Record<string, any>) {
    const { id, author } = message;
    if (!author || author.bot || author.id === UserStore.getCurrentUser()?.id) return 0;
    let added = 0;
    for (const url of message.content?.match(MUSIC_LINK) ?? []) {
        if (recs.some(rec => rec.url === url && rec.fromId === author.id)) continue;
        recs.push({ id, url, fromId: author.id, from: author.global_name ?? author.username, t: timestampFromSnowflake(id), title: embedTitle(message), done: false });
        added++;
    }
    return added;
}

function save() {
    recs = recs.sort((a, b) => b.t - a.t).slice(0, settings.store.maxStored);
    return DataStore.set(STORE_KEY, recs);
}

async function catchUp() {
    if (catching) return { added: 0, ok: true };
    catching = true;
    const startedAt = Date.now();
    const since = lastSeen;
    let added = 0;
    let ok = true;
    try {
        const channels = ChannelStore.getChannels()
            .filter(channel => isWanted(channel) && channel.last_message_id && timestampFromSnowflake(channel.last_message_id) > since)
            .sort((a, b) => timestampFromSnowflake(b.last_message_id) - timestampFromSnowflake(a.last_message_id))
            .slice(0, settings.store.maxChannels);
        for (const { id } of channels) {
            let after = snowflakeAt(since);
            try {
                for (let page = 0; page < MAX_PAGES; page++) {
                    const { body } = await RestAPI.get<Record<string, any>[]>({ url: `/channels/${id}/messages`, query: { limit: PAGE_SIZE, after } });
                    for (const message of body) added += collect(message);
                    if (body.length < PAGE_SIZE) break;
                    after = body.reduce((newest, message) => BigInt(message.id) > BigInt(newest) ? message.id : newest, after);
                }
            } catch (error) {
                ok = false;
                log.error("[SongRecsInbox] Could not check a DM.", error);
            }
            await new Promise(resolve => setTimeout(resolve, 400));
        }
    } finally {
        catching = false;
    }
    if (added) {
        await save();
        if (settings.store.toastOnCatchUp) showToast?.(`Song recs inbox: caught up on ${added} new recommendation${added === 1 ? "" : "s"}.`, "success");
    }
    if (ok) {
        lastSeen = startedAt;
        caughtUp = true;
        await saveLastSeen();
    }
    return { added, ok };
}

function onConnected() {
    caughtUp = !settings.store.catchUp;
    clearTimeout(connectTimer);
    if (!caughtUp) connectTimer = setTimeout(catchUp, CONNECT_DELAY_MS);
}

definePlugin({
    name: "SongRecsInbox",
    description: "Collects music links friends send you in DMs into a private inbox, including ones sent while Discord was closed. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Media", "Utility"],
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
                    { name: "all", label: "all", value: "all" },
                ],
            }],
            execute(args, ctx) {
                const all = findOption<string>(args, "show", "new") === "all";
                const lines = recs.filter(({ done }) => all || !done).slice(0, LISTED).map(({ done, title = "Link", from, t, url }, i) =>
                    `${i + 1}. ${done ? `~~${title}~~` : title} from **${from}** (${fromNow(t)})\n<${url}>`);
                sendBotMessage(ctx.channel.id, {
                    content: lines.length
                        ? `**Song recs inbox**\n${lines.join("\n")}\n\nMark one as heard with /recsdone.`
                        : "Your inbox is empty. Music links friends send you in DMs show up here.",
                });
            },
        },
        {
            name: "recscatchup",
            description: "Check your DMs now for song recommendations you missed.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const { added, ok } = await catchUp();
                sendBotMessage(ctx.channel.id, {
                    content: !ok
                        ? "Couldn't finish checking your DMs. Try again in a minute."
                        : added
                            ? `Found ${added} new recommendation${added === 1 ? "" : "s"}. Use /recs to see them.`
                            : "You're all caught up. No new recommendations.",
                });
            },
        },
        {
            name: "recsdone",
            description: "Mark a recommendation from /recs as listened.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "number",
                description: "Its number in the unlistened list.",
                type: ApplicationCommandOptionType.INTEGER,
                required: true,
            }],
            async execute(args, ctx) {
                const target = recs.filter(({ done }) => !done)[findOption(args, "number", 0) - 1];
                if (!target) {
                    sendBotMessage(ctx.channel.id, { content: "No unlistened recommendation with that number." });
                    return;
                }
                target.done = true;
                await save();
                sendBotMessage(ctx.channel.id, { content: `Marked **${target.title ?? "that song"}** from ${target.from} as listened.` });
            },
        },
        {
            name: "recsclear",
            description: "Delete everything in your song recs inbox.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                recs = [];
                await DataStore.del(STORE_KEY);
                sendBotMessage(ctx.channel.id, { content: "Song recs inbox cleared." });
            },
        },
    ],

    gateway: {
        READY: onConnected,
        MESSAGE_CREATE(message: Record<string, any>) {
            if (caughtUp) lastSeen = Date.now();
            if (!message.guild_id && isWanted(ChannelStore.getChannel(message.channel_id)) && collect(message)) save();
        },
        MESSAGE_UPDATE(message: Record<string, any>) {
            const title = embedTitle(message);
            const untitled = title ? recs.filter(rec => rec.id === message.id && !rec.title) : [];
            for (const rec of untitled) rec.title = title;
            if (untitled.length) save();
        },
    },

    async start() {
        recs = (await DataStore.get<Rec[]>(STORE_KEY)) ?? [];
        lastSeen = (await DataStore.get<number>(LAST_SEEN_KEY)) ?? Date.now() - settings.store.firstRunBackfillDays * DAY;
        saveTimer = setInterval(saveLastSeen, SAVE_MS);
        onConnected();
    },

    stop() {
        clearInterval(saveTimer);
        clearTimeout(connectTimer);
        saveLastSeen();
    },
});
