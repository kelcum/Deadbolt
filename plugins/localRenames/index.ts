import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { dispatchGatewayEvent } from "@api/Gateway";
import { RestAPI } from "@api/RestAPI";
import { migratePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin from "@utils/types";

const STORE_KEY = "Deadbolt_LocalRenames";
const READY_DELAY_MS = 3000;
const DM = 1;
const THREADS = [10, 11, 12];

type Kind = "guilds" | "channels";
type Payload = Record<string, any>;

let names: Record<Kind, Record<string, string>> = { guilds: {}, channels: {} };
const originals = new Map<string, string>();
const payloads = new Map<string, [event: string, payload: Payload]>();
let readyTimer: ReturnType<typeof setTimeout> | undefined;

const save = () => DataStore.set(STORE_KEY, names);

function rename(kind: Kind, target?: Payload) {
    const custom = target && names[kind][target.id];
    if (!custom || typeof target.name !== "string" || target.name === custom) return false;
    originals.set(target.id, target.name);
    target.name = custom;
    return true;
}

const renameAll = (list?: Payload[]) => (list ?? []).filter(channel => rename("channels", channel)).length > 0;

function renameGuild(guild: Payload) {
    const own = rename("guilds", guild.properties ? { id: guild.id, get name() { return guild.properties.name; }, set name(name) { guild.properties.name = name; } } : guild);
    const channels = renameAll(guild.channels);
    const threads = renameAll(guild.threads);
    return own || channels || threads;
}

async function refresh(kind: Kind, id: string) {
    const { body } = await RestAPI.get<Payload>(`/${kind}/${id}`);
    const event = kind === "guilds" ? "GUILD_UPDATE" : THREADS.includes(body.type) ? "THREAD_UPDATE" : "CHANNEL_UPDATE";
    originals.set(id, body.name);
    payloads.set(id, [event, body]);
    dispatchGatewayEvent(event, { ...body });
}

async function applyAll() {
    for (const kind of ["guilds", "channels"] as const) {
        for (const id of Object.keys(names[kind])) {
            if (!(id in names[kind])) continue;
            await refresh(kind, id).catch(error => log.warn(`[LocalRenames] Could not rename ${id}.`, error));
            await new Promise(resolve => setTimeout(resolve, 500));
        }
    }
}

const renamedChannel = (channel: Payload) => {
    const saved = payloads.get(channel.id);
    if (saved) payloads.set(channel.id, [saved[0], { ...channel }]);
    return rename("channels", channel) ? channel : undefined;
};

const nameOption = [{ name: "name", description: "The name you want to see.", type: ApplicationCommandOptionType.STRING, required: true }];

async function setName(kind: Kind, id: string, name: string | undefined) {
    if (name) names[kind][id] = name;
    else delete names[kind][id];
    await save();
    await refresh(kind, id).catch(error => log.warn(`[LocalRenames] Could not refresh ${id}.`, error));
}

migratePluginSettings("LocalRenames", "Local renames");

definePlugin({
    name: "LocalRenames",
    description: "Rename servers, channels and group chats just for you, without changing anything for anyone else. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Customisation", "Organisation"],

    commands: [
        {
            name: "localrename",
            description: "Rename the channel or group chat you're in, only for you.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: nameOption,
            async execute(args, ctx) {
                const name = findOption(args, "name", "").trim().slice(0, 100);
                if (!name || ctx.channel.type === DM) {
                    sendBotMessage(ctx.channel.id, { content: name ? "One-on-one chats are named after the person, so they can't be renamed here. Friend nicknames can do that." : "Type the name you want." });
                    return;
                }
                await setName("channels", ctx.channel.id, name);
                sendBotMessage(ctx.channel.id, { content: `This chat now shows as **${name}** for you.` });
            },
        },
        {
            name: "localrenameserver",
            description: "Rename the server you're in, only for you.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: nameOption,
            async execute(args, ctx) {
                const name = findOption(args, "name", "").trim().slice(0, 100);
                if (!name || !ctx.guild) {
                    sendBotMessage(ctx.channel.id, { content: name ? "Run this inside the server you want to rename." : "Type the name you want." });
                    return;
                }
                await setName("guilds", ctx.guild.id, name);
                sendBotMessage(ctx.channel.id, { content: `This server now shows as **${name}** for you.` });
            },
        },
        {
            name: "localrenamereset",
            description: "Put the original names back for this channel and its server.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                if (names.channels[ctx.channel.id]) await setName("channels", ctx.channel.id, undefined);
                if (ctx.guild && names.guilds[ctx.guild.id]) await setName("guilds", ctx.guild.id, undefined);
                sendBotMessage(ctx.channel.id, { content: "Original names are back." });
            },
        },
        {
            name: "localrenamelist",
            description: "Show everything you've renamed.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const lines = (["guilds", "channels"] as const).flatMap(kind => Object.entries(names[kind])
                    .map(([id, name]) => `${kind === "guilds" ? "Server" : "Chat"} **${name}** (was ${originals.get(id) ?? "unknown"})`));
                sendBotMessage(ctx.channel.id, { content: lines.join("\n") || "You haven't renamed anything." });
            },
        },
    ],

    onBeforeRestRequest({ method, url, body }) {
        const [, kind, id] = method === "PATCH" && /^\/(guilds|channels)\/(\d+)(?:\?|$)/.exec(url) || [];
        if (id && body?.name && body.name === names[kind as Kind][id]) body.name = originals.get(id) ?? body.name;
    },

    gatewayBefore: {
        READY(data: Payload) {
            const guilds = (data.guilds ?? []).filter(renameGuild).length > 0;
            const chats = renameAll(data.private_channels);
            if (guilds || chats) return data;
        },
        GUILD_CREATE: guild => renameGuild(guild) ? guild : undefined,
        GUILD_UPDATE: guild => rename("guilds", guild) ? guild : undefined,
        CHANNEL_CREATE: renamedChannel,
        CHANNEL_UPDATE: renamedChannel,
        THREAD_CREATE: renamedChannel,
        THREAD_UPDATE: renamedChannel,
        THREAD_LIST_SYNC: data => renameAll(data.threads) ? data : undefined,
    },

    gateway: {
        READY() {
            clearTimeout(readyTimer);
            readyTimer = setTimeout(applyAll, READY_DELAY_MS);
        },
    },

    async start() {
        names = (await DataStore.get<typeof names>(STORE_KEY)) ?? names;
        if (equicord.stores.me()) applyAll();
    },

    stop() {
        clearTimeout(readyTimer);
        const renamed = [...Object.keys(names.guilds), ...Object.keys(names.channels)];
        names = { guilds: {}, channels: {} };
        for (const id of renamed) {
            const saved = payloads.get(id);
            if (saved) dispatchGatewayEvent(saved[0], { ...saved[1], name: originals.get(id) ?? saved[1].name });
        }
        payloads.clear();
        originals.clear();
    },
});
