import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { formatDay } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

const GRIDS_KEY = "Deadbolt_Heatmap_Grids";
const SINCE_KEY = "Deadbolt_Heatmap_Since";
const SLOTS = 7 * 24;
const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const LEVELS = ["·", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

migratePluginSettings("ActivityHeatmap", "Activity heatmap");

const settings = definePluginSettings({
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Don't count messages sent by bots.",
        default: true,
    },
});

let grids: Record<string, number[]> = {};
let since = Date.now();
let dirty = false;
let flushTimer: ReturnType<typeof setInterval> | undefined;

const emptyGrid = () => new Array<number>(SLOTS).fill(0);

function flush() {
    if (!dirty) return;
    dirty = false;
    DataStore.set(GRIDS_KEY, grids);
}

function combine(ids: string[]) {
    const total = emptyGrid();
    for (const id of ids) grids[id]?.forEach((n, i) => { total[i] += n; });
    return total;
}

function render(title: string, grid: number[]) {
    const count = grid.reduce((a, b) => a + b, 0);
    if (!count) return `No messages seen yet for ${title}. Check back after the app has been open a while.`;

    const max = Math.max(...grid);
    const rows = DAYS.map((day, d) => `${day}  ${grid.slice(d * 24, d * 24 + 24).map(n => LEVELS[n ? Math.max(1, Math.round((n / max) * 8)) : 0]).join("")}`);
    const best = grid
        .map((n, i) => ({ n, i }))
        .filter(({ n }) => n)
        .sort((a, b) => b.n - a.n)
        .slice(0, 3)
        .map(({ i }) => `${DAYS[Math.floor(i / 24)]} ${String(i % 24).padStart(2, "0")}:00`);

    return [
        `**Activity heatmap: ${title}**`,
        "```",
        "     0     6     12    18",
        ...rows,
        "```",
        `Busiest hours: ${best.join(", ")} (your local time)`,
        `Based on ${count} messages seen since ${formatDay(since)}.`,
    ].join("\n");
}

definePlugin({
    name: "ActivityHeatmap",
    description: "Shows when a server is busiest, based on the messages your client has seen, so you know when to post. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Servers", "Utility"],
    settings,

    commands: [{
        name: "heatmap",
        description: "Show when this server is most active.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [{
            name: "scope",
            description: "Which servers to include.",
            type: ApplicationCommandOptionType.STRING,
            choices: [
                { name: "server", value: "server" },
                { name: "all", value: "all" },
            ],
        }],
        execute(args, ctx) {
            const { guild } = ctx;
            const content = guild && findOption<string>(args, "scope", "server") !== "all" ? render(guild.name, combine([guild.id])) : render("all servers", combine(Object.keys(grids)));
            sendBotMessage(ctx.channel.id, { content });
        },
    }, {
        name: "heatmapclear",
        description: "Delete all stored activity data.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        async execute(_, ctx) {
            grids = {};
            since = Date.now();
            await DataStore.setMany([[GRIDS_KEY, grids], [SINCE_KEY, since]]);
            sendBotMessage(ctx.channel.id, { content: "Activity data cleared." });
        },
    }],

    gateway: {
        MESSAGE_CREATE({ guild_id, timestamp, author }: Record<string, any>) {
            if (!guild_id || (settings.store.ignoreBots && author?.bot)) return;
            const sent = new Date(timestamp);
            (grids[guild_id] ??= emptyGrid())[((sent.getDay() + 6) % 7) * 24 + sent.getHours()]++;
            dirty = true;
        },
    },

    async start() {
        grids = (await DataStore.get<typeof grids>(GRIDS_KEY)) ?? {};
        const saved = await DataStore.get<number>(SINCE_KEY);
        since = saved ?? Date.now();
        if (!saved) await DataStore.set(SINCE_KEY, since);
        flushTimer = setInterval(flush, 60_000);
    },

    stop() {
        clearInterval(flushTimer);
        flush();
    },
});
