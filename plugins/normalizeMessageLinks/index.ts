import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const DISCORD_LINK_RE = /(https?:\/\/)(?:ptb\.|canary\.)discord(?:app)?\.com(\/channels\/(?:\d+|@me)\/\d+(?:\/\d+)?)/gi;

function normalizeLinks(content: string): string {
    return content.replace(DISCORD_LINK_RE, "$1discord.com$2");
}

definePlugin({
    name: "NormalizeMessageLinks",
    description: "Strip canary/ptb from message links",
    authors: [Devs.bb010g],
    tags: ["Chat"],

    onBeforeMessageSend(_channelId, message) {
        if (typeof message.content === "string" && message.content.includes("/channels/")) {
            message.content = normalizeLinks(message.content);
        }
    },

    onBeforeMessageEdit(_channelId, _messageId, message) {
        if (typeof message.content === "string" && message.content.includes("/channels/")) {
            message.content = normalizeLinks(message.content);
        }
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.content === "string" && msg.content.includes("/channels/")) {
                const next = normalizeLinks(msg.content);
                if (next !== msg.content) {
                    msg.content = next;
                    return msg;
                }
            }
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (typeof msg?.content === "string" && msg.content.includes("/channels/")) {
                const next = normalizeLinks(msg.content);
                if (next !== msg.content) {
                    msg.content = next;
                    return msg;
                }
            }
        },
    },
});
