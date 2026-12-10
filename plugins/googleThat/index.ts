const { OptionType, definePlugin, definePluginSettings } = equicord;
const { ApplicationCommandOptionType, findOption } = equicord.commands;

function getMessage(opts: Equicord.CommandArgument[]) {
    const inputOption = findOption(opts, "input", "");

    let queryURL = "" + searchEngines[settings.store.defaultEngine] + encodeURIComponent(inputOption);

    if (settings.store.customEngineURL) {
        queryURL = "" + [settings.store.customEngineURL] + encodeURIComponent(inputOption);
    }

    if (settings.store.hyperlink && !settings.store.embed) {
        return `[${inputOption}](<${queryURL}>)`;
    }
    else if (settings.store.hyperlink) {
        return `[${inputOption}](${queryURL})`;
    }
    else if (!settings.store.embed) {
        return `<${queryURL}>`;
    }
    else {
        return queryURL;
    }
}

const searchEngines: Record<string, string> = {
    "Google": "https://www.google.com/search?q=",
    "Bing": "https://www.bing.com/search?q=",
    "Yahoo": "https://search.yahoo.com/search?p=",
    "DuckDuckGo": "https://duckduckgo.com/?q=",
    "Baidu": "https://www.baidu.com/s?wd=",
    "Yandex": "https://yandex.com/search/?text=",
    "Ecosia": "https://www.ecosia.org/search?q=",
    "Ask": "https://www.ask.com/web?q=",
    "AOL": "https://search.aol.com/aol/search?q=",
    "LetMeGoogleThatForYou": "https://letmegooglethat.com/?q="
};

const settings = definePluginSettings({
    hyperlink: {
        type: OptionType.BOOLEAN,
        description: "If the sent link should hyperlink with the query as the label",
        default: false
    },
    embed: {
        type: OptionType.BOOLEAN,
        description: "If the sent link should render an embed",
        default: true
    },
    defaultEngine: {
        type: OptionType.SELECT,
        description: "The search engine to use",
        options: Object.keys(searchEngines).map((key, index) => ({
            label: key,
            value: key,
            default: index === 0
        }))
    },
    customEngineURL: {
        description: "The URL of the Engine you wish to use",
        type: OptionType.STRING,
        placeholder: ""
    }
});

definePlugin({
    name: "GoogleThat",
    description: "Adds a command to send a internet search link",
    tags: ["Commands", "Utility"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    settings,
    commands: [
        {
            name: "googlethat",
            description: "send a search engine link",
            options: [
                {
                    name: "input",
                    description: "The search query",
                    type: ApplicationCommandOptionType.STRING,
                    required: true,
                }
            ],
            execute: opts => ({
                content: getMessage(opts)
            }),
        }
    ]
});
