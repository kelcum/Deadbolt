const { OptionType, definePlugin, definePluginSettings, messages } = equicord;

const PRESET_QUOTES = [
    "Explode",
    "Read if cute",
    "Have a nice day!",
    "Starting Lightcord...",
    "Loading 0BDFDB.plugin.js...",
    "Installing BetterDiscord...",
    "h",
    "shhhhh did you know that you're my favorite user? But don't tell the others!!",
    "Today's video is sponsored by Raid Shadow Legends, one of the biggest mobile role-playing games of 2019 and it's totally free!",
    "Never gonna give you up, Never gonna let you down",
    "( ͡° ͜ʖ ͡°)",
    "(ﾉ◕ヮ◕)ﾉ*:･ﾟ✧",
    "You look so pretty today!",
    "Thinking of a funny quote...",
    "3.141592653589793",
    "meow",
    "Welcome, friend",
    "If you, or someone you love, has Ligma, please see the Ligma health line at https://bit.ly/ligma_hotline",
    "Trans Rights",
    "I’d just like to interject for a moment. What you’re refering to as Linux, is in fact, GNU/Linux, or as I’ve recently taken to calling it, GNU plus Linux.",
    "You're doing good today!",
    "Don't worry, it's nothing 9 cups of coffee couldn't solve!",
    "\uFFFD(repeat like 30 times)",
    "a light amount of tomfoolery is okay",
    "do you love?",
    "horror",
    "so eepy",
    "So without further ado, let's just jump right into it!",
    "Dying is absolutely safe",
    "hey you! you're cute :))",
    "heya ~",
    "<:trolley:997086295010594867>",
    "Time is gone, space is insane. Here it comes, here again.",
    "sometimes it's okay to just guhhhhhhhhhhhhhh",
    "Welcome to nginx!",
];

const DISCORD_PRESET_QUOTES = [
    "Discord was almost called Bonfire before we picked our name. It was meant to be nice and cozy.",
    "Discord was almost called Wyvern before we picked our name. Not too proud of that one.",
    "Our logo's name is Clyde.",
    "There are a bunch of hidden 'Easter Eggs' in the app that happen when you click certain things...",
    "Discord started as a game company making a mobile game called Fates Forever.",
    "Discord's official birthday is May 13, 2015.",
    "In Discord's early days, light theme was the only theme. Scary times.",
    "Shift + Esc marks an entire server as read.",
    "Pressing Ctrl + K (or Cmd + K on Mac) opens the Quick Switcher.",
];

const NO_QUOTES_QUOTE = "Did you really disable all loading quotes? What a buffoon you are...";

const settings = definePluginSettings({
    replaceEvents: {
        description: "Should this plugin also apply during events with special event themed quotes? (e.g. Halloween)",
        type: OptionType.BOOLEAN,
        default: true,
    },
    enablePluginPresetQuotes: {
        description: "Enable the quotes preset by this plugin",
        type: OptionType.BOOLEAN,
        default: true,
    },
    enableDiscordPresetQuotes: {
        description: "Enable Discord's preset quotes (including event quotes, during events)",
        type: OptionType.BOOLEAN,
        default: false,
    },
    additionalQuotes: {
        description: "Additional custom quotes to possibly appear, separated by the below delimiter",
        type: OptionType.STRING,
        default: "",
    },
    additionalQuotesDelimiter: {
        description: "Delimiter for additional quotes",
        type: OptionType.STRING,
        default: "|",
    },
});

function pickQuote(): string {
    const pool: string[] = [];
    if (settings.store.enableDiscordPresetQuotes) pool.push(...DISCORD_PRESET_QUOTES);
    if (settings.store.enablePluginPresetQuotes) pool.push(...PRESET_QUOTES);
    const custom = String(settings.store.additionalQuotes || "");
    if (custom) {
        const delim = settings.store.additionalQuotesDelimiter || "|";
        pool.push(...custom.split(delim).map(s => s.trim()).filter(Boolean));
    }
    if (!pool.length) return NO_QUOTES_QUOTE;
    return pool[Math.floor(Math.random() * pool.length)];
}

definePlugin({
    name: "LoadingQuotes",
    description: "Replace Discords loading quotes",
    tags: ["Appearance", "Fun", "Customisation"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "KraXen72", id: "379304073515499530" },
        { name: "UlyssesZhan", id: "586808226058862623" },
    ],
    settings,

    commands: [
        {
            name: "loadingquote",
            description: "Pick a random loading quote from your configured LoadingQuotes pool",
            usage: "/loadingquote",
            execute(ctx) {
                messages.sendBotMessage(ctx.channelId, pickQuote());
                return { cancel: true };
            },
        },
    ],
});
