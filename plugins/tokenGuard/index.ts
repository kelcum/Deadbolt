import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { holdMessage } from "@utils/discord";
import { confirmAction } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { secretWarning } from "../shared/secrets";

const settings = definePluginSettings({
    discordTokens: {
        type: OptionType.BOOLEAN,
        description: "Catch anything shaped like a Discord account or bot token.",
        default: true,
    },
    privateKeys: {
        type: OptionType.BOOLEAN,
        description: "Catch SSH, PGP and other private key blocks.",
        default: true,
    },
    apiKeys: {
        type: OptionType.BOOLEAN,
        description: "Catch common API keys such as GitHub, AWS, Stripe, OpenAI, Anthropic, Google and Slack.",
        default: true,
    },
    passwords: {
        type: OptionType.BOOLEAN,
        description: "Catch lines like password: something or pwd=something.",
        default: true,
    },
    checkEdits: {
        type: OptionType.BOOLEAN,
        description: "Also check messages when you edit them.",
        default: true,
    }
});

const CONFIRM_WINDOW_MS = 15_000;
const armed = new Map<string, { expires: number; timer: ReturnType<typeof setTimeout>; }>();

function clearArmed() {
    for (const entry of armed.values()) clearTimeout(entry.timer);
    armed.clear();
}

function guard(channelId: string, content: string) {
    const why = secretWarning(content, settings.store);
    if (!why) return;

    const key = `${channelId}:${content}`;
    const prior = armed.get(key);
    if (prior && prior.expires > Date.now()) return;
    clearTimeout(prior?.timer);

    if (armed.size >= 100) clearArmed();
    const timer = setTimeout(() => {
        if (armed.get(key)?.timer === timer) armed.delete(key);
    }, CONFIRM_WINDOW_MS);
    armed.set(key, { expires: Date.now() + CONFIRM_WINDOW_MS, timer });

    showToast?.(`Not sent. ${why} Press send again within 15 seconds to send it anyway.`, "critical");
    return why;
}

definePlugin({
    name: "TokenGuard",
    description: "Stops a message from sending when it contains a Discord token, a private key, an API key or a password, unless you press send again.",
    tags: ["Utility", "Chat"],
    authors: [DeadboltDevs.K3],
    enabledByDefault: true,
    settings,

    onBeforeMessageSend(channelId, messageObj, options) {
        const why = guard(channelId, messageObj.content);
        if (why) return holdMessage(channelId, messageObj, options, { title: "Send it anyway?", why });
    },

    onBeforeMessageEdit(channelId, messageId, messageObj) {
        const why = settings.store.checkEdits && guard(channelId, messageObj.content);
        if (!why) return;
        const { content } = messageObj;
        confirmAction({
            title: "Save this edit?",
            body: why,
            confirmText: "Save anyway",
            onConfirm() {
                RestAPI.patch({ url: `/channels/${channelId}/messages/${messageId}`, body: { content } })
                    .catch(() => showToast?.("Could not save the edit.", "critical"));
            },
        });
        return { cancel: true };
    },

    stop() {
        clearArmed();
    }
});
