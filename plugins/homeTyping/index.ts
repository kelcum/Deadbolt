import { addServerListElement, updateServerListElement } from "@api/ServerList";
import { ChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const typing = new Map<string, { channel: string; timer: number; }>();
let removeIndicator: (() => void) | undefined;
let animation: number | undefined;
let phase = 0;

function dots(): Equicord.UiNode {
    phase = (phase + 1) % 3;
    return {
        type: "row", gap: 3, align: "center", justify: "center",
        children: [0, 1, 2].map(i => ({ type: "dot", size: 6, color: i === phase ? "#ffffff" : "#afb6ff" })),
    };
}

function finish(key: string) {
    const entry = typing.get(key);
    if (!entry) return;
    clearTimeout(entry.timer);
    typing.delete(key);
    if (typing.size) return;
    clearInterval(animation);
    removeIndicator?.();
    removeIndicator = undefined;
}

function clear() {
    for (const key of typing.keys()) finish(key);
}

definePlugin({
    name: "HomeTyping",
    description: "Changes the home button to a typing indicator if someone in your dms is typing",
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
            if (removeIndicator) return;
            removeIndicator = addServerListElement("home-typing", { position: "home", node: dots() });
            animation = setInterval(() => updateServerListElement("home-typing", { node: dots() }), 250);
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
