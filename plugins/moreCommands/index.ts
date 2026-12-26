import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, OptionalMessageOption, RequiredMessageOption, sendBotMessage } from "@api/Commands";
import { saveBytes } from "@api/Files";
import { canvas, decode, encodeGif, encodePng } from "@api/Images";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { commandImage } from "@utils/commandImage";
import { Devs, EquicordDevs } from "@utils/constants";
import { getDebugInfo } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    addFreakyEnding: {
        type: OptionType.BOOLEAN,
        description: "Add 👅 or ❤️ at the end",
        default: false,
    },
    uwuEveryMessage: {
        description: "Make every single message uwuified",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: false,
    },
    uwuEverything: {
        hidden: true,
        description: "Makes *all* text uwuified - really bad idea",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
});

const charMap: Record<string, string> = {
    q: "𝓺", w: "𝔀", e: "𝓮", r: "𝓻", t: "𝓽", y: "𝔂", u: "𝓾", i: "𝓲", o: "𝓸", p: "𝓹",
    a: "𝓪", s: "𝓼", d: "𝓭", f: "𝓯", g: "𝓰", h: "𝓱", j: "𝓳", k: "𝓴", l: "𝓵", z: "𝔃",
    x: "𝔁", c: "𝓬", v: "𝓿", b: "𝓫", n: "𝓷", m: "𝓶", Q: "𝓠", W: "𝓦", E: "𝓔", R: "𝓡",
    T: "𝓣", Y: "𝓨", U: "𝓤", I: "𝓘", O: "𝓞", P: "𝓟", A: "𝓐", S: "𝓢", D: "𝓓", F: "𝓕",
    G: "𝓖", H: "𝓗", J: "𝓙", K: "𝓚", L: "𝓛", Z: "𝓩", X: "𝓧", C: "𝓒", V: "𝓥", B: "𝓑",
    N: "𝓝", M: "𝓜",
};

const morseMap: Record<string, string> = {
    A: ".-", B: "-...", C: "-.-.", D: "-..", E: ".", F: "..-.",
    G: "--.", H: "....", I: "..", J: ".---", K: "-.-", L: ".-..",
    M: "--", N: "-.", O: "---", P: ".--.", Q: "--.-", R: ".-.",
    S: "...", T: "-", U: "..-", V: "...-", W: ".--", X: "-..-",
    Y: "-.--", Z: "--..",
    "0": "-----", "1": ".----", "2": "..---", "3": "...--", "4": "....-",
    "5": ".....", "6": "-....", "7": "--...", "8": "---..", "9": "----.",
    " ": "/",
};
const reverseMorse: Record<string, string> = Object.fromEntries(Object.entries(morseMap).map(([k, v]) => [v, k]));

const endings = [
    "rawr x3", "OwO", "UwU", "o.O", "-.-", ">w<", "(⑅˘꒳˘)", "(ꈍᴗꈍ)", "(˘ω˘)", "(U ᵕ U❁)",
    "σωσ", "òωó", "(///ˬ///✿)", "(U ﹏ U)", "( ͡o ω ͡o )", "ʘwʘ", ":3", ":3", ":3", "XD",
    "nyaa~~", "mya", ">_<", "😳", "🥺", "😳😳😳", "rawr", "^^", "^^;;", "(ˆ ﻌ ˆ)♡",
    "^•ﻌ•^", "/(^•ω•^)", "(✿oωo)",
];

const uwuReplacements: [string, string][] = [
    ["small", "smol"], ["cute", "kawaii"], ["fluff", "floof"], ["love", "luv"],
    ["stupid", "baka"], ["what", "nani"], ["meow", "nya"], ["hello", "hewwo"],
];

const kaomoji: Record<string, string> = {
    lenny: "( ͡° ͜ʖ ͡°)",
    dissatisfaction: " ＞﹏＜",
    smug: "ಠ_ಠ",
    happy: "ヽ(´▽`)/",
    crying: "ಥ_ಥ",
    angry: "ヽ(｀Д´)ﾉ",
    anger: "ヽ(ｏ`皿′ｏ)ﾉ",
    joy: "<(￣︶￣)>",
    blush: "૮ ˶ᵔ ᵕ ᵔ˶ ა",
    confused: "(•ิ_•ิ)?",
    sleeping: "(ᴗ_ᴗ)",
    laughing: "o(≧▽≦)o",
    giving: "(ﾉ◕ヮ◕)ﾉ*:･ﾟ✧",
    peace: "✌(◕‿-)✌",
    ending1: "Ꮺ ָ࣪ ۰ ͙⊹",
    uwu: "(>⩊<)",
    comfy: "(─‿‿─)♡",
    lovehappy: "(*≧ω≦*)",
    loveee: "(⁄ ⁄>⁄ ▽ ⁄<⁄ ⁄)",
    give: "(ノ= ⩊ = )ノ",
    lovegive: "ღゝ◡╹)ノ♡",
    music: "(￣▽￣)/♫•¨•.¸¸♪",
    stars: ".𖥔 ݁ ˖๋ ࣭ ⭑",
    lovegiving: "⸜(｡˃ ᵕ ˂ )⸝♡",
};

const RESTRICTED_GUILD_IDS = new Set(["1173279886065029291", "1015060230222131221"]);
const PRIVACY_SETTINGS_HINT = "Check your [privacy settings](<https://support.discord.com/hc/en-us/articles/21864805694999-Data-Used-to-Improve-Discord>).";

let startedAt = Date.now();

function mock(input: string): string {
    let out = "";
    for (let i = 0; i < input.length; i++) {
        out += i % 2 ? input[i].toUpperCase() : input[i].toLowerCase();
    }
    return out;
}

function makeFreaky(text: string): string {
    let out = (text.trim() || "freaky").split("").map(c => charMap[c] || c).join("");
    if (settings.store.addFreakyEnding) out += Math.random() < 0.25 ? " 👅" : " ❤️";
    return out;
}

function isMorse(text: string): boolean {
    return /^[.\-/ ]+$/.test(text);
}

function toMorse(text: string): string {
    return text.toUpperCase().split("").map(ch => morseMap[ch] ?? "").join(" ");
}

function fromMorse(text: string): string {
    const raw = text.split(" ").map(code => reverseMorse[code] ?? "").join("").toLowerCase();
    return raw.charAt(0).toUpperCase() + raw.slice(1);
}

function uwuify(message: string): string {
    const words = message.match(/\S+|\s+/g);
    if (!words) return "";
    let answer = "";
    for (const w of words) {
        if (w.split("").every(ch => ch === w[0]) || w.startsWith("https://")) {
            answer += w;
            continue;
        }
        let replaced = false;
        let next = w;
        for (const [from, to] of uwuReplacements) {
            const re = new RegExp(`\\b${from}\\b`, "gi");
            const updated = next.replace(re, to);
            if (updated !== next) {
                next = updated;
                replaced = true;
            }
        }
        answer += replaced ? next : w.replace(/n(?=[aeo])/g, "ny").replace(/l|r/g, "w");
    }
    return `${answer} ${endings[Math.floor(Math.random() * endings.length)]}`;
}

interface CloudUser {
    member: { id: string; avatar?: string };
    affinity: number;
}

let generation = 0;

async function saveFriendCloud(users: CloudUser[], token: number) {
    const high = users[0].affinity;
    const low = users[users.length - 1].affinity;
    const layers: { image: Equicord.ImageFrame; x: number; y: number; width: number; height: number }[] = [];
    for (const { member, affinity } of users) {
        if (token !== generation) return;
        const path = member.avatar
            ? "avatars/" + member.id + "/" + member.avatar + ".webp?size=256"
            : "embed/avatars/" + Number(BigInt(member.id) % 5n) + ".png";
        let image: Equicord.ImageFrame;
        try {
            const response = await fetch("https://cdn.discordapp.com/" + path);
            if (!response.ok) continue;
            [image] = await decode(await response.bytes());
            if (!image) continue;
        } catch {
            continue;
        }
        const { width, height, data } = image;
        for (let y = 0; y < height; y++) {
            const normalized = (2 * y + 1) / height - 1;
            const edge = Math.round(width * (1 - Math.sqrt(1 - normalized ** 2)) / 2);
            for (let x = 0; x < edge; x++) {
                data[4 * (y * width + x) + 3] = 0;
                data[4 * (y * width + width - x - 1) + 3] = 0;
            }
        }
        const size = high === low ? 180 : Math.round(120 + 120 * (affinity - low) / (high - low));
        // Place the highest affinity first and search outwards for a free circle.
        for (let step = 0; ; step++) {
            const radius = 18 * Math.sqrt(step);
            const x = Math.round(radius * Math.cos(step * 2.4) - size / 2);
            const y = Math.round(radius * Math.sin(step * 2.4) - size / 2);
            if (layers.some(layer => {
                const delta = (size - layer.width) / 2;
                return (x - layer.x + delta) ** 2 + (y - layer.y + delta) ** 2 < ((size + layer.width) / 2 + 4) ** 2;
            })) continue;
            layers.push({ image, x, y, width: size, height: size });
            break;
        }
    }
    if (token !== generation) return;
    if (!layers.length) throw new Error("Could not load any avatars.");
    const left = Math.min(...layers.map(item => item.x)) - 8;
    const top = Math.min(...layers.map(item => item.y)) - 8;
    for (const item of layers) {
        item.x -= left;
        item.y -= top;
    }
    const width = Math.max(...layers.map(item => item.x + item.width)) + 8;
    const height = Math.max(...layers.map(item => item.y + item.height)) + 8;
    const bytes = await encodePng(await canvas(width, height, layers));
    if (generation === token) await saveBytes("friendcloud.png", bytes);
}

function calculateAffinityScore(affinity: Record<string, any>): number {
    const weights = {
        friend: 0.15,
        dm: 0.30,
        vc: 0.25,
        serverMsg: 0.20,
        communication: 0.10,
    };
    let score = 0;
    if (affinity.is_friend ?? affinity.isFriend) score += weights.friend * 100;
    score += Number(affinity.dm_probability ?? affinity.dmProbability ?? 0) * weights.dm * 100;
    score += Number(affinity.vc_probability ?? affinity.vcProbability ?? 0) * weights.vc * 100;
    score += Number(affinity.server_message_probability ?? affinity.serverMessageProbability ?? 0) * weights.serverMsg * 100;
    score += Number(affinity.communication_probability ?? affinity.communicationProbability ?? 0) * weights.communication * 100;
    return Math.round(Math.min(100, Math.max(0, score)) * 100) / 100;
}

function extractUrlsFromProto(base64: string): string[] {
    try {
        const raw = atob(base64);
        const matches = raw.match(/https:\/\/[a-zA-Z0-9._~:/?#[\]@!$&'()*+,;=%-]+/g) ?? [];
        const gifs = matches.filter(u =>
            /\.gif(?:$|\?)|tenor\.com|giphy\.com|klipy\.com|media\.discordapp\.net/i.test(u)
        );
        return [...new Set(gifs)];
    } catch {
        return [];
    }
}

const kaomojiCommands: Equicord.SlashCommand[] = Object.entries(kaomoji).map(([name, face]) => ({
    name,
    description: name === "lenny" ? "Sends a lenny face" : face,
    options: [OptionalMessageOption],
    execute: opts => ({
        content: findOption(opts, "message", "") + " " + face,
    }),
}));

const coreCommands: Equicord.SlashCommand[] = [
    {
        name: "systeminfo",
        description: "Shows system information",
        options: [],
        execute: (opts, ctx) => {
            const dbg = getDebugInfo?.();
            if (!dbg) {
                sendBotMessage(ctx.channel.id, { content: "Failed to fetch system information" });
                return;
            }
            const info = [
                `> **Platform**: ${dbg.os} (${dbg.arch})`,
                `> **Client**: Deadbolt ${dbg.equicordVersion} (${dbg.gitHash})`,
                `> **Plugins**: ${dbg.enabledCount}/${dbg.totalPlugins} enabled`,
                `> **Commands**: ${dbg.commandCount}`,
            ].join("\n");
            return { content: info };
        },
    },
    {
        name: "getuptime",
        description: "Returns the system uptime",
        execute: () => {
            const uptime = (Date.now() - startedAt) / 1000;
            return { content: `> **System Uptime**: ${Math.floor(uptime / 60)} minutes` };
        },
    },
    {
        name: "gettime",
        description: "Returns the current server time",
        execute: () => {
            const currentTime = new Date().toLocaleString();
            return { content: `> **Current Time**: ${currentTime}` };
        },
    },
    {
        name: "choose",
        description: "Randomly chooses from provided options",
        options: [
            {
                name: "choices",
                description: "Comma-separated list of choices",
                type: ApplicationCommandOptionType.STRING,
                required: true,
            },
        ],
        execute: opts => {
            const choices = findOption(opts, "choices", "").split(",").map(c => c.trim());
            const choice = choices[Math.floor(Math.random() * choices.length)];
            return { content: `I choose: ${choice}` };
        },
    },
    {
        name: "rolldice",
        description: "Roll a die with the specified number of sides",
        options: [RequiredMessageOption],
        execute: opts => {
            const sides = parseInt(findOption(opts, "message", "6"));
            const roll = Math.floor(Math.random() * sides) + 1;
            return { content: `You rolled a ${roll}!` };
        },
    },
    {
        name: "flipcoin",
        description: "Flips a coin and returns heads or tails",
        options: [],
        execute: () => {
            const flip = Math.random() < 0.5 ? "Heads" : "Tails";
            return { content: `The coin landed on: ${flip}` };
        },
    },
    {
        name: "ask",
        description: "Ask a yes/no question and get an answer",
        options: [RequiredMessageOption],
        execute: opts => {
            const question = findOption(opts, "message", "");
            const responses = ["Yes", "No", "Maybe", "Ask again later", "Definitely not", "It is certain"];
            const response = responses[Math.floor(Math.random() * responses.length)];
            return { content: `${question} - ${response}` };
        },
    },
    {
        name: "randomanimal",
        description: "Get a random cat picture",
        options: [
            {
                name: "animal",
                description: "pick your animal",
                type: ApplicationCommandOptionType.STRING,
                required: true,
                choices: [
                    { name: "cat", value: "cat", label: "cat" },
                    { name: "dog", value: "dog", label: "dog" },
                ],
            },
        ],
        execute: async (opts, ctx) => {
            const animal = findOption<string>(opts, "animal");
            const url = animal === "dog" ? "https://api.thedogapi.com/v1/images/search" : "https://api.thecatapi.com/v1/images/search";
            try {
                const response = await fetch(url);
                if (!response.ok) throw new Error(`Failed to fetch ${animal} image`);
                const data = await response.json<Array<{ url: string; }>>();
                return { content: data[0].url };
            } catch {
                sendBotMessage(ctx.channel.id, { content: "Sorry, couldn't fetch a cat picture right now 😿" });
            }
        },
    },
    {
        name: "randomnumber",
        description: "Generates a random number between two values",
        options: [
            {
                name: "min",
                description: "Minimum value",
                type: ApplicationCommandOptionType.INTEGER,
                required: true,
            },
            {
                name: "max",
                description: "Maximum value",
                type: ApplicationCommandOptionType.INTEGER,
                required: true,
            },
        ],
        execute: opts => {
            const min = parseInt(findOption(opts, "min", "0"));
            const max = parseInt(findOption(opts, "max", "100"));
            const number = Math.floor(Math.random() * (max - min + 1)) + min;
            return { content: `Random number between ${min} and ${max}: ${number}` };
        },
    },
    {
        name: "transform",
        description: "Transform your text with the specified option",
        options: [
            {
                name: "text",
                description: "TEXT TO UPPERCASE",
                type: ApplicationCommandOptionType.STRING,
                required: true,
            },
            {
                name: "transformation",
                description: "transformation to apply to your text",
                type: ApplicationCommandOptionType.STRING,
                required: true,
                choices: [
                    { name: "toLowerCase", value: "toLowerCase", label: "toLowerCase" },
                    { name: "toUpperCase", value: "toUpperCase", label: "toUpperCase" },
                    { name: "toLocaleLowerCase", value: "toLocaleLowerCase", label: "toLocaleLowerCase" },
                    { name: "toLocaleUpperCase", value: "toLocaleUpperCase", label: "toLocaleUpperCase" },
                    { name: "stay the same", value: "same", label: "stay the same" },
                ],
            },
            {
                name: "repeat",
                description: "how many times to repeat",
                type: ApplicationCommandOptionType.INTEGER,
                required: false,
            },
            {
                name: "reverse",
                description: "reverse your text",
                type: ApplicationCommandOptionType.BOOLEAN,
                required: false,
            },
            {
                name: "normalize",
                description: "which normailze option to use",
                type: ApplicationCommandOptionType.STRING,
                required: false,
                choices: [
                    { name: "NFC", value: "NFC", label: "NFC" },
                    { name: "NFD", value: "NFD", label: "NFD" },
                    { name: "NFKC", value: "NFKC", label: "NFKC" },
                    { name: "NFKD", value: "NFKD", label: "NFKD" },
                ],
            },
        ],
        execute: opts => {
            let text = findOption<string>(opts, "text", "");
            const transform = findOption<string>(opts, "transformation");
            const repeat = findOption<number>(opts, "repeat") ?? 1;
            const normalize = findOption<string>(opts, "normalize");
            const reverse = findOption<boolean>(opts, "reverse");

            if (transform !== "same") {
                text = (text as any)[transform!]?.call(text) ?? text;
            }

            if (normalize) text = text.normalize(normalize);
            if (reverse) text = text.split("").reverse().join("");

            return { content: text.repeat(repeat) };
        },
    },
    {
        name: "wordcount",
        description: "Counts the number of words in a message",
        options: [RequiredMessageOption],
        inputType: ApplicationCommandInputType.BOT,
        execute: (opts, ctx) => {
            const message = findOption(opts, "message", "");
            const wordCount = message.trim().split(/\s+/).length;
            sendBotMessage(ctx.channel.id, { content: `The message contains ${wordCount} words.` });
        },
    },
    {
        name: "countdown",
        description: "Starts a countdown from a specified number",
        options: [
            {
                name: "number",
                description: "Number to countdown from (max 10)",
                type: ApplicationCommandOptionType.INTEGER,
                required: true,
            },
        ],
        inputType: ApplicationCommandInputType.BOT,
        execute: async (opts, ctx) => {
            const number = Math.min(parseInt(findOption(opts, "number", "5")), 10);
            if (isNaN(number) || number < 1) {
                sendBotMessage(ctx.channel.id, { content: "Please provide a valid number between 1 and 10!" });
                return;
            }
            sendBotMessage(ctx.channel.id, { content: `Starting countdown from ${number}...` });
            for (let i = number; i >= 0; i--) {
                await new Promise(resolve => setTimeout(resolve, 1000));
                sendBotMessage(ctx.channel.id, { content: i === 0 ? "🎉 Go! 🎉" : `${i}...` });
            }
        },
    },
    {
        name: "nekos",
        description: "Send Neko",
        execute: async () => {
            const res = await fetch("https://nekos.best/api/v2/neko");
            const data = await res.json<{ results: Array<{ url?: string | null; }>; }>();
            return { content: data.results[0].url ?? "" };
        },
    },
    {
        name: "anime-boys",
        description: "Send cute anime boys",
        options: [
            {
                name: "cat",
                description: "If set, this will send exclusively cute anime cat boys",
                type: ApplicationCommandOptionType.BOOLEAN,
                required: false,
            },
        ],
        execute: async opts => {
            const sub = findOption<boolean>(opts, "cat") ? "animecatboys" : "cuteanimeboys";
            const res = await fetch(`https://www.reddit.com/r/${sub}/top.json?limit=100&t=all`);
            const { children } = (await res.json<{ data: { children: Array<{ data: { url?: string; }; }>; }; }>()).data;
            return { content: children[Math.floor(Math.random() * children.length)].data.url ?? "" };
        },
    },
    {
        name: "ping",
        description: "Pings the bot to check if it's responding",
        options: [],
        inputType: ApplicationCommandInputType.BOT,
        execute: (opts, ctx) => {
            sendBotMessage(ctx.channel.id, { content: "Pong!" });
        },
    },
    {
        name: "echo",
        description: "Sends a message as Clyde (locally)",
        options: [OptionalMessageOption],
        inputType: ApplicationCommandInputType.BOT,
        execute: (opts, ctx) => {
            sendBotMessage(ctx.channel.id, { content: findOption(opts, "message", "") });
        },
    },
    {
        name: "mock",
        description: "mOcK PeOpLe",
        options: [RequiredMessageOption],
        execute: opts => ({
            content: mock(findOption(opts, "message", "")),
        }),
    },
    {
        inputType: ApplicationCommandInputType.BUILT_IN_TEXT,
        name: "slap",
        description: "Slap someone/something.",
        options: [{
            name: "victim",
            description: "Thing to slap",
            required: true,
            type: ApplicationCommandOptionType.STRING,
        }],
        execute: opts => {
            const victim = findOption<string>(opts, "victim");
            return { content: `<@${UserStore.getCurrentUser()?.id}> slaps ${victim} around a bit with a large trout` };
        },
    },
    {
        name: "freaky",
        description: "it's freaky.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [{
            name: "message",
            description: "yoooo freaky",
            type: ApplicationCommandOptionType.STRING,
            required: true,
        }],
        execute: (opts, ctx) => {
            void RestAPI.post({
                url: `/channels/${ctx.channel.id}/messages`,
                body: { content: makeFreaky(findOption(opts, "message", "")) },
            });
        },
    },
    {
        inputType: ApplicationCommandInputType.BUILT_IN_TEXT,
        name: "morse",
        description: "Translate to or from Morse code",
        options: [
            {
                name: "text",
                description: "Text to convert",
                type: ApplicationCommandOptionType.STRING,
                required: true,
            },
        ],
        execute: opts => {
            const input = findOption<string>(opts, "text", "");
            return { content: isMorse(input) ? fromMorse(input) : toMorse(input) };
        },
    },
    {
        name: "uwuify",
        description: "uwuifies your messages",
        options: [RequiredMessageOption],
        execute: opts => ({
            content: uwuify(findOption(opts, "message", "")),
        }),
    },
    {
        name: "gifroulette",
        description: "Tempt fate and send a gif",
        execute: async (opts, ctx) => {
            if (RESTRICTED_GUILD_IDS.has(ctx.guild?.id ?? "")) {
                sendBotMessage(ctx.channel.id, { content: "This command is restricted in this server." });
                return;
            }
            const res = await RestAPI.get<{ settings?: string; }>({ url: "/users/@me/settings-proto/2" });
            const gifs = typeof res.body?.settings === "string" ? extractUrlsFromProto(res.body.settings) : [];
            if (!gifs.length) return;
            return { content: gifs[Math.floor(Math.random() * gifs.length)] };
        },
    },
    {
        inputType: ApplicationCommandInputType.BUILT_IN,
        name: "friendcloud",
        description: "Display user you most interact with in a cloud",
        options: [
            {
                name: "count",
                description: "Number of users to display",
                type: ApplicationCommandOptionType.NUMBER,
                required: false,
            },
        ],
        execute: async (opts, ctx) => {
            const token = generation;
            const count = findOption(opts, "count", 25);
            if (!Number.isInteger(count) || count < 1 || count > 120) {
                sendBotMessage(ctx.channel.id, { content: "Choose between 1 and 120 users." });
                return;
            }
            try {
                const res = await RestAPI.get<{ user_affinities?: any[]; }>({ url: "/users/@me/affinities/users" });
                const affinities = res.body?.user_affinities ?? [];
                if (!affinities.length) {
                    sendBotMessage(ctx.channel.id, { content: `No affinities found. ${PRIVACY_SETTINGS_HINT}` });
                    return;
                }
                const users = affinities
                    .map((e: any) => ({ member: UserStore.getUser(String(e.user_id ?? e.other_user_id ?? e.otherUserId)), affinity: calculateAffinityScore(e) }))
                    .filter((x): x is CloudUser => typeof x.member?.id === "string" && Number.isFinite(x.affinity))
                    .sort((a, b) => b.affinity - a.affinity)
                    .slice(0, count);
                if (!users.length) {
                    sendBotMessage(ctx.channel.id, { content: `No valid users found in affinities. ${PRIVACY_SETTINGS_HINT}` });
                    return;
                }
                await saveFriendCloud(users, token);
            } catch (e: unknown) {
                if (e instanceof Error) sendBotMessage(ctx.channel.id, { content: e.message });
            }
        },
    },
    {
        inputType: ApplicationCommandInputType.BUILT_IN,
        name: "imgtogif",
        description: "Allows you to turn an image to a gif",
        options: [
            {
                name: "image",
                description: "Image attachment to use",
                type: ApplicationCommandOptionType.ATTACHMENT,
            },
            {
                name: "width",
                description: "Width of the gif",
                type: ApplicationCommandOptionType.INTEGER,
            },
            {
                name: "height",
                description: "Height of the gif",
                type: ApplicationCommandOptionType.INTEGER,
            },
        ],
        async execute(opts, ctx) {
            try {
                const token = generation;
                const image = await commandImage(ctx.channel.id);
                if (!image) return;
                const w = findOption(opts, "width", undefined);
                const h = findOption(opts, "height", undefined);
                const width = w ?? (h === undefined ? image.width : Math.round(image.width * h / image.height));
                const height = h ?? (w === undefined ? image.height : Math.round(image.height * w / image.width));
                if (![width, height].every(n => Number.isInteger(n) && n > 0) || width * height > 4096 ** 2 || Math.max(width, height) > 65535) {
                    throw new Error("Invalid GIF dimensions. Use positive dimensions up to 16 megapixels.");
                }
                const frame = await canvas(width, height, [{ image, x: 0, y: 0, width, height }]);
                const bytes = await encodeGif([frame]);
                if (generation === token) await saveBytes("image.gif", bytes);
            } catch (error) {
                sendBotMessage(ctx.channel.id, { content: String(error) });
            }
        },
    },
];

migratePluginSettings("MoreCommands", "FriendCloud", "GifRoulette", "ImgToGif", "MoreKaomoji");

definePlugin({
    name: "MoreCommands",
    description: "Adds various fun and useful commands",
    tags: ["Commands", "Fun", "Shortcuts"],
    authors: [Devs.Arjix, Devs.amy, Devs.Samu, EquicordDevs.zyqunix, EquicordDevs.ShadyGoat, Devs.thororen, Devs.Korbo, Devs.nyx, Devs.Samwich, EquicordDevs.Fafa, Devs.JacobTm, EquicordDevs.voidbbg],
    settings,
    commands: [...coreCommands, ...kaomojiCommands],

    start() {
        startedAt = Date.now();
    },

    stop() {
        generation++;
    },

    onBeforeMessageSend(_channelId, message) {
        if (message.content.trim().startsWith("/")) return;
        if (settings.store.uwuEveryMessage) {
            message.content = uwuify(message.content);
        }
    },

    onBeforeMessageEdit(_channelId, _messageId, message) {
        if (settings.store.uwuEveryMessage) {
            message.content = uwuify(message.content);
        }
    },
});
