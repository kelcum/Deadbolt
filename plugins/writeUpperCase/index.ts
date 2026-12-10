const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    blockedWords: {
        type: OptionType.STRING,
        description: "Strings not to capitilise (seperate with a comma)",
        default: "http, https, ok",
    },
});

definePlugin({
    name: "WriteUpperCase",
    description: "Changes the first Letter of each Sentence in Message Inputs to Uppercase",
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    tags: ["Appearance", "Customisation", "Chat"],
    settings,

    onBeforeMessageSend(_, message) {
        if (!message.content || message.content.trim().startsWith("/")) return;
        const blocked = settings.store.blockedWords
            .split(",")
            .map(word => word.trim().toLowerCase())
            .filter(Boolean);
        message.content = message.content
            .split(/(?<=[.!?]+['")\]]*)(\s+)/)
            .map((part, i) =>
                i % 2 === 1 || blocked.some(word => part.toLowerCase().startsWith(word))
                    ? part
                    : part.charAt(0).toUpperCase() + part.slice(1),
            )
            .join("");
    },
});
