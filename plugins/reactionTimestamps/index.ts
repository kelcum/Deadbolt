import { UserStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

interface Reaction {
    channel_id: string;
    message_id: string;
    user_id: string;
    emoji: { id?: string; name: string };
    optimistic?: boolean;
    burst?: boolean;
}

const times = new Map<string, { user: string; emoji: string; time: number }>();

function key(event: Reaction) {
    return `${event.channel_id}:${event.message_id}:${event.emoji.id || event.emoji.name}:${event.user_id}:${Boolean(event.burst)}`;
}

function forget(prefix: string) {
    for (const id of times.keys()) if (id.startsWith(prefix)) times.delete(id);
}

definePlugin({
    name: "ReactionTimestamps",
    description: "Shows when people reacted from the message menu.",
    authors: [EquicordDevs.Kurt],
    tags: ["Reactions", "Chat"],

    gateway: {
        READY() { times.clear(); },
        MESSAGE_REACTION_ADD(event: Reaction) {
            if (event.optimistic || !event.emoji?.name || !event.user_id || !event.message_id || !event.channel_id) return;
            const id = key(event);
            times.delete(id);
            times.set(id, { user: event.user_id, emoji: event.emoji.id ? `:${event.emoji.name}:` : event.emoji.name, time: Date.now() });
            if (times.size > 2000) times.delete(times.keys().next().value!);
        },
        MESSAGE_REACTION_REMOVE(event: Reaction) {
            if (event.emoji) times.delete(key(event));
        },
        MESSAGE_REACTION_REMOVE_EMOJI(event: Reaction) {
            if (event.emoji) forget(`${event.channel_id}:${event.message_id}:${event.emoji.id || event.emoji.name}:`);
        },
        MESSAGE_REACTION_REMOVE_ALL(event: Reaction) {
            forget(`${event.channel_id}:${event.message_id}:`);
        },
        MESSAGE_DELETE({ channel_id, id }: { channel_id: string; id: string }) {
            forget(`${channel_id}:${id}:`);
        },
    },

    contextMenus: {
        message(children, { channelId, messageId }) {
            if (!channelId || !messageId) return;
            const prefix = `${channelId}:${messageId}:`;
            if (![...times.keys()].some(id => id.startsWith(prefix))) return;
            children.push({
                id: "reaction-times", label: "Reaction Times", icon: "icons/Clock.svg",
                onClick() {
                    const rows: Equicord.UiNode[] = [];
                    for (const [id, { user, emoji, time }] of times) {
                        if (!id.startsWith(prefix)) continue;
                        const member = UserStore.getUser(user);
                        const name = member?.global_name || member?.username || user;
                        rows.push({
                            type: "row", gap: 8, align: "center",
                            children: [
                                { type: "avatar", userId: user, name, size: 28 },
                                { type: "text", text: `${emoji}  ${name}` },
                                { type: "text", text: new Date(time).toLocaleString(), color: "muted", size: 12 },
                            ],
                        });
                    }
                    if (rows.length) openModal({ title: "Reaction Times", body: { type: "scroll", height: 400, gap: 8, children: rows } });
                },
            });
        },
    },

    stop() { times.clear(); },
});
