import { MessageType } from "../shared/discord";
import { removeCancelledSend } from "../shared/messages";

const { OptionType, definePlugin, definePluginSettings, messages, stores, log } = equicord;

const sedRegex = /^s(?<sep>[/|$#@!])(?<match>(?!\1)(?:(?![^\\]\1).)*.|)\1(?<replace>(?!\1)(?:(?![^\\]\1).)*.|)\1?(?<modes>[rgmisudyv]*)$/;
const settings = definePluginSettings({
    regexByDefault: {
        description: "Inverts the `r` flag, so using the `r` flag enables non-regex mode, and omitting it uses regex mode.",
        type: OptionType.BOOLEAN,
        default: false
    }
});

async function searchReplace(channelId: string, content: string, nonce: string) {
    removeCancelledSend(channelId, nonce);

    const me = stores.currentUser()?.id;
    const editable = (message: Equicord.RawMessage) => message.author.id === me && (message.type === MessageType.Default || message.type === MessageType.Reply);
    // Equicord's store only has the messages it saw since start, so older ones come from the channel's history.
    const toEdit = stores.messages(channelId).findLast(editable) ?? (await messages.fetch(channelId, { limit: 50 })).find(editable);
    if (!toEdit) return;

    const groups = content.match(sedRegex)?.groups;
    if (groups?.match == null || groups?.replace == null || groups?.modes == null) return;

    let { match: pattern, replace, modes } = groups;
    const flags = modes.split("");
    const isRegex = flags.includes("r") !== settings.store.regexByDefault;

    if (!isRegex) {
        const escapeChars = /\\([*?+/])/g;
        pattern = pattern.replace(escapeChars, (_, x) => x);
        replace = replace.replace(escapeChars, (_, x) => x);
    }

    let find: string | RegExp = pattern;
    if (isRegex) {
        try {
            const regexFlags = flags.filter(f => "gmisudyv".includes(f)).join("");
            find = new RegExp(pattern, regexFlags);
        } catch {
            return;
        }
    }

    const replaced = flags.includes("g") ? toEdit.content.replaceAll(find, replace) : toEdit.content.replace(find, replace);
    if (!replaced.trim() && !toEdit.attachments?.length) {
        await messages.delete(channelId, toEdit.id);
    } else if (replaced !== toEdit.content) {
        await messages.edit(channelId, toEdit.id, { content: replaced });
    }
}

definePlugin({
    name: "SedEnhanced",
    description: "Expands on Discord's rudimentary `sed` support.",
    authors: [
        { name: "dawn", id: "604653220341743618" },
        { name: "Willow", id: "965933914092888074" },
        { name: "kat", id: "665120188047556609" },
    ],
    tags: ["Chat"],
    settings,
    onBeforeMessageSend(channelId, message) {
        if (!sedRegex.test(message.content)) return;
        setTimeout(() => searchReplace(channelId, message.content, message.nonce).catch(error => log.error("Could not apply the substitution:", error)), 0);
        return { cancel: true };
    }
});
