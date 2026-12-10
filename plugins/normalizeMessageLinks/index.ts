const { definePlugin, native, stores, ui } = equicord;

const DISCORD_LINK_RE = /(https?:\/\/)(?:ptb\.|canary\.)discord(?:app)?\.com(\/channels\/(?:\d+|@me)\/\d+(?:\/\d+)?)/gi;

function normalizeLinks(content: string): string {
    return content.replace(DISCORD_LINK_RE, "$1discord.com$2");
}

let removeMenu: (() => void) | undefined;

definePlugin({
    name: "NormalizeMessageLinks",
    description: "Strip canary/ptb from message links",
    authors: [{ name: "bb010g", id: "72791153467990016" }],
    tags: ["Chat"],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "normalize-message-link-copy",
            label: "Copy Normalized Message Link",
            icon: "icons/Link.svg",
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("Select a message to copy its link.", "warning");
                    return;
                }
                const ch = stores.channel(event.channelId);
                const guildSegment = event.guildId || (typeof ch?.guild_id === "string" && ch.guild_id) || "@me";
                const link = `https://discord.com/channels/${guildSegment}/${event.channelId}/${event.messageId}`;
                if (native.copyToClipboard?.(link)) {
                    native.showToast?.("Copied normalized message link.", "success");
                } else {
                    native.showToast?.(link, "info");
                }
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = undefined;
    },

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
