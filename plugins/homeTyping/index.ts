import { addServerListElement } from "@api/ServerList";
import { ChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openChannel } from "@utils/native";
import definePlugin from "@utils/types";

const typing = new Map<string, { channel: string; timer: number; }>();
let removeIndicator: (() => void) | undefined;

function finish(key: string) {
    const entry = typing.get(key);
    if (!entry) return;
    clearTimeout(entry.timer);
    typing.delete(key);
    if (typing.size) return;
    removeIndicator?.();
    removeIndicator = undefined;
}

function clear() {
    for (const key of typing.keys()) finish(key);
}

definePlugin({
    name: "HomeTyping",
    description: "Shows a typing indicator under Home when someone is typing in your direct messages.",
    tags: ["Chat"],
    authors: [Devs.Samwich],
    gateway: {
        READY: clear,
        TYPING_START({ channel_id, user_id }) {
            const self = UserStore.getCurrentUser()?.id;
            if (!self || !user_id || user_id === self) return;
            const channel = ChannelStore.getChannel(channel_id);
            if (channel?.type !== 1 && channel?.type !== 3) return;
            const key = channel_id + ":" + user_id;
            const previous = typing.get(key);
            if (previous) clearTimeout(previous.timer);
            typing.set(key, { channel: channel_id, timer: setTimeout(() => finish(key), 10000) });
            removeIndicator ??= addServerListElement("home-typing", {
                position: "above", priority: 100, label: "•••", showLabel: true,
                tooltip: "Someone is typing in your direct messages",
                onClick() {
                    const first = typing.values().next().value;
                    if (first) openChannel?.(first.channel);
                },
            });
        },
        MESSAGE_CREATE({ channel_id, author }) {
            if (author?.id) finish(channel_id + ":" + author.id);
        },
        CHANNEL_DELETE({ id }) {
            for (const [key, entry] of typing) {
                if (entry.channel === id) finish(key);
            }
        },
    },
    stop: clear,
});
