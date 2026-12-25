import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { containsBlockedKeywords, splitPatterns } from "@utils/blockedKeywords";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    blockedWords: {
        type: OptionType.STRING,
        description: "Comma-separated list of words to block",
        default: "",
        restartNeeded: true,
    },
    useRegex: {
        type: OptionType.BOOLEAN,
        description: "Use each value as a regular expression when checking message content (advanced)",
        default: false,
        restartNeeded: true,
    },
    regexHelper: {
        type: OptionType.COMPONENT,
        description: "Test your regular expressions against a sample input",
        render: () => renderRegexHelper(),
        onAction: (action, value) => {
            if (action === "test") testInput = value ?? "";
        },
        hidden() { return !this.store.useRegex; },
    },
    caseSensitive: {
        type: OptionType.BOOLEAN,
        description: "Whether to use a case sensitive search or not",
        default: false,
        restartNeeded: true,
    },
    ignoreBlockedMessages: {
        type: OptionType.BOOLEAN,
        description: "Exclude matching messages from unread activity instead of showing a click-to-reveal row.",
        default: true,
        restartNeeded: true,
    },
});

let selfId: string | null = null;
let testInput = "";

function renderRegexHelper(): Equicord.UiNode | null {
    if (!settings.store.useRegex) return null;

    const patterns = splitPatterns(settings.store.blockedWords);
    const flags = settings.store.caseSensitive ? "" : "i";
    const children: Equicord.UiNode[] = [
        { type: "heading", title: "Regex Helper", description: "Test your regular expressions against a sample input." },
        {
            type: "input",
            id: "regex-helper-input",
            value: testInput,
            placeholder: "Input to test...",
            action: "test",
        },
    ];

    if (patterns.length === 0) {
        children.push({ type: "notice", color: "warn", text: "No patterns configured" });
    } else {
        for (const pattern of patterns) {
            try {
                const re = new RegExp(pattern, flags);
                const matched = re.test(testInput);
                children.push({
                    type: "card",
                    gap: 4,
                    padding: 8,
                    bordered: true,
                    children: [
                        {
                            type: "row",
                            gap: 8,
                            justify: "between",
                            children: [
                                { type: "text", text: pattern, size: 13, weight: 600, color: "text" },
                                {
                                    type: "text",
                                    text: matched ? "Matched" : "No match",
                                    size: 12,
                                    weight: 600,
                                    color: matched ? "link" : "muted",
                                },
                            ],
                        },
                    ],
                });
            } catch (e: unknown) {
                children.push({
                    type: "notice",
                    color: "danger",
                    text: `${pattern}: ${e instanceof Error ? e.message : String(e)}`,
                });
            }
        }
    }

    return { type: "card", gap: 8, padding: 10, bordered: true, children };
}

function handleMessageEvent(data: Record<string, any>) {
    if (!data) return;
    const myId = selfId ?? UserStore.getCurrentUser()?.id ?? null;
    if (myId && data.author?.id === myId) return;
    if (containsBlockedKeywords(data, settings.store)) return false;
}

definePlugin({
    name: "BlockKeywords",
    description: "Blocks messages containing specific user-defined keywords, as if the user sending them was blocked.",
    authors: [EquicordDevs.catcraft, EquicordDevs.secp192k1],
    tags: ["Appearance", "Customisation", "Privacy"],
    settings,

    start() {
        const me = UserStore.getCurrentUser();
        selfId = typeof me?.id === "string" ? me.id : null;
    },

    stop() {
        selfId = null;
        testInput = "";
    },

    gateway: {
        READY(data: { user?: { id?: string; }; }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
    },

    renderMessageAccessory({ message }) {
        if (handleMessageEvent(message) !== false) return;
        return settings.store.ignoreBlockedMessages
            ? { type: "hide_message" }
            : { type: "content_warning", onClick: true };
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (settings.store.ignoreBlockedMessages) return handleMessageEvent(data);
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (settings.store.ignoreBlockedMessages) return handleMessageEvent(data);
        },
    },
});
