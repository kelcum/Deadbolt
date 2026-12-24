import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { holdMessage } from "@utils/discord";
import { showAlert } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const ARM_WINDOW_MS = 15_000;
const MAX_CHANNELS = 100;

const settings = definePluginSettings({
    windowSeconds: {
        type: OptionType.NUMBER,
        description: "How many seconds after a message counts as a possible accidental repeat",
        default: 10,
    },
});

const lastSentByChannel = new Map<string, { content: string; at: number; }>();
const armed = new Map<string, number>();

function reset() {
    lastSentByChannel.clear();
    armed.clear();
}

definePlugin({
    name: "DoubleSendGuard",
    description: "Warns when you're about to send the exact same message twice in a row in the same channel. Catches an accidental double send from lag or a stray extra Enter.",
    tags: ["Utility", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    onBeforeMessageSend(channelId, message, options) {
        const content = message.content.trim();
        if (!content) return;

        const now = Date.now();
        const key = `${channelId}:${content}`;
        const expires = armed.get(key) ?? 0;
        armed.delete(key);
        if (expires > now) return;

        const last = lastSentByChannel.get(channelId);
        if (last?.content !== content || now - last.at >= Math.max(1, settings.store.windowSeconds) * 1000) return;

        if (armed.size >= MAX_CHANNELS) armed.clear();
        armed.set(key, now + ARM_WINDOW_MS);
        showAlert("Send it again?", "You just sent this exact message in this channel. Press send again if that's what you meant.");
        return holdMessage(channelId, message, options, { title: "Send it again?", why: "You just sent this exact text in this channel." });
    },

    gateway: {
        READY: reset,
        MESSAGE_CREATE({ channel_id, author, content }: { channel_id: string; author?: { id: string; }; content?: string; }) {
            const text = content?.trim();
            if (!text || author?.id !== UserStore.getCurrentUser()?.id) return;
            lastSentByChannel.delete(channel_id);
            lastSentByChannel.set(channel_id, { content: text, at: Date.now() });
            if (lastSentByChannel.size > MAX_CHANNELS) lastSentByChannel.delete(lastSentByChannel.keys().next().value!);
        },
    },

    stop: reset,
});
