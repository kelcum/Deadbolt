import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { reactorRow, type Reactor } from "@utils/reactionUsers";
import definePlugin from "@utils/types";

interface Reaction {
    channel_id: string;
    message_id: string;
    user_id: string;
    emoji: { id?: string; name?: string; };
    member?: { user?: Reactor; };
    optimistic?: boolean;
    burst?: boolean;
    type?: number;
}

const times = new Map<string, { user: Reactor; label: string; at: number; }>();
let panel: Equicord.CustomModalHandle | undefined;
let selected = "";

function prefix(event: Reaction) {
    return event.channel_id + ":" + event.message_id + ":";
}

function key(event: Reaction) {
    return prefix(event) + (event.emoji.id || event.emoji.name) + ":" + (event.burst || event.type === 1 ? 1 : 0) + ":" + event.user_id;
}

function rows(target: string) {
    return [...times].filter(([id]) => id.startsWith(target)).reverse();
}

function body(): Equicord.UiNode {
    const entries = rows(selected);
    if (!entries.length) return { type: "text", text: "No observed reactions remain." };
    return {
        type: "scroll", id: "reaction-times", height: 360, gap: 6,
        children: entries.map(([, { user, label, at }]) => reactorRow(user, true, label + " · " + new Date(at).toLocaleString())),
    };
}

function refresh() {
    panel?.update({ body: body() });
}

function clear(target: string) {
    for (const id of times.keys()) {
        if (id.startsWith(target)) times.delete(id);
    }
    if (selected && target.startsWith(selected)) refresh();
}

function reset() {
    times.clear();
    panel?.close();
    panel = undefined;
    selected = "";
}

definePlugin({
    name: "ReactionTimestamps",
    description: "Show when reactions were observed using the message context menu.",
    authors: [EquicordDevs.Kurt],
    tags: ["Reactions", "Chat"],
    contextMenus: {
        message(children, { channelId, messageId }) {
            if (!channelId || !messageId) return;
            const target = channelId + ":" + messageId + ":";
            if (!rows(target).length) return;
            children.push({
                id: "reaction-timestamps", label: "Reaction Times",
                onClick() {
                    selected = target;
                    if (panel) return refresh();
                    panel = openModal({
                        title: "Observed Reaction Times", body: body(),
                        onClose() { panel = undefined; selected = ""; },
                    });
                    if (!panel.native) panel = undefined;
                },
            });
        },
    },
    gateway: {
        READY: reset,
        MESSAGE_REACTION_ADD(event: Reaction) {
            if (event.optimistic || !event.user_id || !event.emoji?.name) return;
            const id = key(event);
            if (times.has(id)) return;
            const user = event.member?.user;
            times.set(id, {
                user: { id: event.user_id, username: user?.username, global_name: user?.global_name, avatar: user?.avatar },
                label: event.emoji.id ? ":" + event.emoji.name + ":" : event.emoji.name,
                at: Date.now(),
            });
            const oldest = times.keys().next().value;
            if (times.size > 2000 && oldest) times.delete(oldest);
            if (selected && id.startsWith(selected)) refresh();
        },
        MESSAGE_REACTION_REMOVE(event: Reaction) {
            if (event.emoji && times.delete(key(event)) && selected === prefix(event)) refresh();
        },
        MESSAGE_REACTION_REMOVE_ALL(event: Reaction) { clear(prefix(event)); },
        MESSAGE_REACTION_REMOVE_EMOJI(event: Reaction) {
            if (event.emoji) clear(prefix(event) + (event.emoji.id || event.emoji.name) + ":");
        },
        MESSAGE_DELETE({ channel_id, id }: { channel_id: string; id: string }) {
            clear(channel_id + ":" + id + ":");
        },
    },
    stop: reset,
});
