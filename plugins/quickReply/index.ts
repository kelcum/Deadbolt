const { OptionType, definePlugin, definePluginSettings } = equicord;

const MentionOptions = {
    DISABLED: 0,
    ENABLED: 1,
    NO_REPLY_MENTION_PLUGIN: 2,
} as const;

const settings = definePluginSettings({
    shouldMention: {
        type: OptionType.SELECT,
        description: "Ping reply by default",
        options: [
            { label: "Follow NoReplyMention plugin (if enabled)", value: MentionOptions.NO_REPLY_MENTION_PLUGIN, default: true },
            { label: "Enabled", value: MentionOptions.ENABLED },
            { label: "Disabled", value: MentionOptions.DISABLED },
        ],
    },
    ignoreBlockedAndIgnored: {
        type: OptionType.BOOLEAN,
        description: "Ignore messages by blocked/ignored users when navigating",
        default: true,
    },
});

definePlugin({
    name: "QuickReply",
    description: "Reply to (ctrl + up/down) and edit (ctrl + shift + up/down) messages via keybinds",
    tags: ["Chat", "Shortcuts"],
    authors: [
        { name: "fawn", id: "336678828233588736" },
        { name: "V", id: "343383572805058560" },
        { name: "pylix", id: "492949202121261067" },
    ],
    settings,
});
