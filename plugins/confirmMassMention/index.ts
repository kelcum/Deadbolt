import { DeadboltDevs } from "@utils/constants";
import { holdMessage } from "@utils/discord";
import { showAlert } from "@utils/modal";
import definePlugin from "@utils/types";

const CONFIRM_WINDOW_MS = 15_000;

const MENTION_RE = /(?:^|[^\w@])@(everyone|here)\b/;

const armed = new Set<string>();

definePlugin({
    name: "ConfirmMassMention",
    description: "Asks for confirmation before sending a message that pings @everyone or @here, so a typo or fat-finger doesn't blast the whole channel.",
    tags: ["Utility", "Chat"],
    authors: [DeadboltDevs.K3],

    onBeforeMessageSend(channelId, message, options) {
        const match = MENTION_RE.exec(message.content);
        if (!match) return;

        const key = `${channelId}:${message.content}`;
        if (armed.has(key)) return;

        armed.add(key);
        setTimeout(() => armed.delete(key), CONFIRM_WINDOW_MS);

        showAlert(
            `Send @${match[1]}?`,
            `This message will ping @${match[1]}, so everyone ${match[1] === "here" ? "currently online in" : "in"} this channel will be notified. Press send again within 15 seconds if that's what you meant.`,
        );
        return holdMessage(channelId, message, options, { title: `Send @${match[1]}?`, why: `This message will ping @${match[1]}.` });
    },

    gateway: {
        MESSAGE_CREATE({ channel_id, content }: { channel_id: string; content?: string; }) {
            armed.delete(`${channel_id}:${content}`);
        },
    },

    stop() {
        armed.clear();
    },
});
