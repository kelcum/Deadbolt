import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { holdMessage } from "@utils/discord";
import { confirmAction } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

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

const TOKEN_RE = /[\w-]{23,28}\.[\w-]{6}\.[\w-]{27,40}/g;
const MFA_TOKEN_RE = /\bmfa\.[\w-]{80,}/;
const PRIVATE_KEY_RE = /-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----/;
const API_KEY_RES = [
    /\bgh[pousr]_[A-Za-z0-9]{36}\b/,
    /\bgithub_pat_\w{60,}/,
    /\bglpat-[\w-]{20}\b/,
    /\bnpm_[A-Za-z0-9]{36}\b/,
    /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/,
    /\bxox[abprs]-[\w-]{10,}/,
    /\b[sr]k_live_[A-Za-z0-9]{20,}/,
    /\bsk-ant-[\w-]{30,}/,
    /\bsk-(?:proj-)?[\w-]{40,}/,
    /\bAIza[\w-]{35}\b/,
];
const PASSWORD_RE = /\b(?:password|passwd|passwort|pwd)\s*[:=]\s*\S{4,}/i;

const CONFIRM_WINDOW_MS = 15_000;
const armed = new Map<string, { expires: number; timer: ReturnType<typeof setTimeout>; }>();

function clearArmed() {
    for (const entry of armed.values()) clearTimeout(entry.timer);
    armed.clear();
}

function looksLikeDiscordToken(content: string) {
    if (MFA_TOKEN_RE.test(content)) return true;
    for (const [match] of content.matchAll(TOKEN_RE)) {
        try {
            if (/^\d{17,20}$/.test(atob(match.split(".")[0].replace(/-/g, "+").replace(/_/g, "/")))) return true;
        } catch {
            continue;
        }
    }
    return false;
}

function findSecrets(content: string) {
    const { discordTokens, privateKeys, apiKeys, passwords } = settings.store;
    const found: string[] = [];
    if (discordTokens && looksLikeDiscordToken(content)) found.push("a Discord token");
    if (privateKeys && PRIVATE_KEY_RE.test(content)) found.push("a private key");
    if (apiKeys && API_KEY_RES.some(re => re.test(content))) found.push("an API key");
    if (passwords && PASSWORD_RE.test(content)) found.push("a password");
    return found;
}

function guard(channelId: string, content: string) {
    const found = findSecrets(content);
    if (!found.length) return;

    const key = `${channelId}:${content}`;
    const prior = armed.get(key);
    if (prior) {
        clearTimeout(prior.timer);
        armed.delete(key);
        if (prior.expires > Date.now()) return;
    }

    if (armed.size >= 100) clearArmed();
    const timer = setTimeout(() => {
        if (armed.get(key)?.timer === timer) armed.delete(key);
    }, CONFIRM_WINDOW_MS);
    armed.set(key, { expires: Date.now() + CONFIRM_WINDOW_MS, timer });

    const why = `Your message seems to contain ${found.join(" and ")}.`;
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
