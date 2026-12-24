import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore, PermissionStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import definePlugin, { OptionType } from "@utils/types";

const REPLYABLE = [0, 19, 20, 23];
const SEND_URL = /^\/channels\/(\d+)\/messages(?:\?|$)/;

const settings = definePluginSettings({
    mention: {
        type: OptionType.BOOLEAN,
        description: "Ping the author in the reply.",
        default: true,
    },
});

const pending = new Map<string, { messageId: string; quote: string; }>();

const quoteOf = (text: string) => text.trim().split("\n").map(line => `> ${line}`).join("\n");

definePlugin({
    name: "ReplyWithQuote",
    description: "Select part of a message and right click it to reply quoting just that part.",
    tags: ["Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        message(children, { channelId, messageId, selectedText }) {
            const channel = channelId && ChannelStore.getChannel(channelId);
            if (!channel || !messageId || !selectedText?.trim() || !REPLYABLE.includes(MessageStore.getMessage(channelId, messageId)?.type)) return;
            if (channel.guild_id && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)) return;
            children.push({
                id: "vc-reply-with-quote",
                label: "Reply With Quote",
                onClick() {
                    const quote = quoteOf(selectedText);
                    pending.set(channelId, { messageId, quote });
                    insertTextIntoChatInputBox(`${quote}\n`);
                },
            });
        },
    },

    onBeforeRestRequest({ method, url, body }) {
        const channelId = method === "POST" && url.match(SEND_URL)?.[1];
        const reply = channelId && pending.get(channelId);
        if (!reply || typeof body?.content !== "string") return;
        pending.delete(channelId);
        if (body.message_reference || !body.content.includes(reply.quote)) return;
        body.message_reference = { channel_id: channelId, message_id: reply.messageId };
        if (!settings.store.mention) body.allowed_mentions = { parse: ["users", "roles", "everyone"], replied_user: false };
    },

    stop() {
        pending.clear();
    },
});
