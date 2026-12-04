const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    name: {
        type: OptionType.STRING,
        description: "The signature that will be added to the end of your messages",
        default: "a chronic discord user",
    },
    textHeader: {
        type: OptionType.STRING,
        description: "What header to preface text with",
        default: ">",
    },
    isEnabled: {
        type: OptionType.BOOLEAN,
        description: "Toggle functionality",
        default: true,
    },
});

definePlugin({
    name: "Signature",
    description: "Automated fingerprint/end text",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "rini" },
        { name: "Im_Banana", id: "635250116688871425" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    tags: ["Appearance", "Chat"],
    settings,
    onBeforeMessageSend(_, message) {
        const { isEnabled, textHeader, name } = settings.store;
        if (isEnabled) message.content += `\n${textHeader ? textHeader + " " : ""}${name}`;
    },
});
