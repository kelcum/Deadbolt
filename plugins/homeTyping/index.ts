import { addServerListElement, updateServerListElement } from "@api/ServerList";
import { ChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const typing = new Map<string, number>();
let remove: (() => void) | undefined;
let timer: number | undefined;
let phase = 0;

function refresh() {
    const now = Date.now();
    for (const [key, expires] of typing) if (expires <= now) typing.delete(key);
    if (!typing.size) {
        if (timer !== undefined) clearInterval(timer);
        timer = undefined;
        remove?.();
        remove = undefined;
        return;
    }
    const node: Equicord.UiNode = {
        type: "row", gap: 3, align: "center", justify: "center",
        children: [0, 1, 2].map(i => ({ type: "dot", size: 6, color: i === phase ? "#ffffff" : "#afb6ff" })),
    };
    phase = (phase + 1) % 3;
    if (remove) updateServerListElement("home-typing", { node });
    else remove = addServerListElement("home-typing", { position: "home", node });
    timer ??= setInterval(refresh, 250);
}

function clearTyping() {
    typing.clear();
    refresh();
}

definePlugin({
    name: "HomeTyping",
    description: "Changes the home button to a typing indicator if someone in your dms is typing",
    tags: ["Chat"],
    authors: [Devs.Samwich],
    stop: clearTyping,
    gateway: {
        READY: clearTyping,
        TYPING_START({ channel_id, user_id, guild_id }) {
            if (guild_id || !user_id || user_id === UserStore.getCurrentUser()?.id) return;
            const type = ChannelStore.getChannel(channel_id)?.type;
            if (type !== 1 && type !== 3) return;
            typing.set(`${channel_id}:${user_id}`, Date.now() + 10000);
            if (!remove) refresh();
        },
        MESSAGE_CREATE({ channel_id, author }) {
            if (typing.delete(`${channel_id}:${author?.id}`) && !typing.size) refresh();
        },
        CHANNEL_DELETE({ id }) {
            for (const key of typing.keys()) if (key.startsWith(`${id}:`)) typing.delete(key);
            if (!typing.size) refresh();
        },
    },
});
