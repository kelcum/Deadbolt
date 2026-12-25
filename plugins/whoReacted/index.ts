import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { MessageStore, PermissionStore } from "@api/Stores";
import { Devs, PermissionsBits } from "@utils/constants";
import { openUserProfile } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    clickableAvatars: {
        description: "While this is enabled, clicking a reacting user's avatar will open their profile instead of adding the reaction",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: () => refreshMessageAccessories(),
    },
    reactionLimit: {
        description: "Only show for messages with at most this many reactions",
        type: OptionType.SLIDER,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 8,
        onChange: () => refreshMessageAccessories(),
    },
    reactorLimit: {
        description: "Only show for reactions with at most this many users who reacted (0 to always show)",
        type: OptionType.NUMBER,
        default: 0,
        onChange: () => refreshMessageAccessories(),
    },
    disableReadOnlyChannels: {
        description: "Disable showing for messages sent in channels that you cannot send messages, such as announcement channels",
        type: OptionType.BOOLEAN,
        default: false,
        onChange: () => refreshMessageAccessories(),
    },
});

interface Reaction {
    emoji: { name: string; id?: string };
    count: number;
    count_details?: { normal: number; burst: number };
}

interface Reactor {
    id: string;
    username: string;
    global_name?: string;
    avatar?: string;
}

const reactors = new Map<string, Promise<Reactor[]>>();
const changed = new Map<string, Reaction[]>();
let requests = Promise.resolve();
let generation = 0;

function reset() {
    generation++;
    requests = Promise.resolve();
    reactors.clear();
    changed.clear();
}

function change(event: Record<string, any>, delta: number) {
    if (event.optimistic || !event.channel_id || !event.message_id) return;
    const { channel_id: channel, message_id: id, emoji } = event;
    const message = MessageStore.getMessage(channel, id);
    const current: Reaction[] = changed.get(id) ?? message?.reactions ?? [];
    const key = emoji?.id || emoji?.name;
    const next = current.filter(r => (r.emoji.id || r.emoji.name) !== key);
    const old = current.find(r => (r.emoji.id || r.emoji.name) === key);
    if (key && delta) {
        const counts = { normal: old?.count ?? 0, burst: 0, ...old?.count_details };
        const type = event.burst || event.type === 1 ? "burst" : "normal";
        counts[type] = Math.max(0, counts[type] + delta);
        const count = counts.normal + counts.burst;
        if (count) next.push({ emoji, count, count_details: counts });
    }
    for (const cacheKey of reactors.keys()) {
        if (cacheKey.startsWith(key ? `${id}:${key}:` : `${id}:`)) reactors.delete(cacheKey);
    }
    if (!message && !changed.has(id)) return;
    changed.set(id, key ? next : []);
    if (changed.size > 500) changed.delete(changed.keys().next().value!);
    updateMessage(channel, id);
}

definePlugin({
    name: "WhoReacted",
    description: "Renders the avatars of users who reacted to a message",
    tags: ["Reactions", "Chat", "Appearance"],
    authors: [Devs.Ven, Devs.KannaDev, Devs.newwares, Devs.paige, Devs.BioTomateDE],
    isVencord: true,
    settings,

    start() {
        addMessageAccessory("WhoReacted", async ({ message, messageId, channelId, channel }) => {
            const list: Reaction[] = changed.get(messageId) ?? message.reactions;
            if (!Array.isArray(list) || !list.length || list.length > settings.store.reactionLimit) return null;
            if (settings.store.disableReadOnlyChannels && channel?.guild_id && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)) return null;
            const run = generation;
            const rows: Equicord.UiNode[] = [];
            for (const { emoji, count, count_details } of list) {
                if (!emoji?.name) continue;
                const name = emoji.id ? `${emoji.name}:${emoji.id}` : emoji.name;
                for (const type of [0, 1]) {
                    const total = type ? count_details?.burst : count_details?.normal ?? count;
                    if (!total || (settings.store.reactorLimit && total > settings.store.reactorLimit)) continue;
                    const key = `${messageId}:${emoji.id || emoji.name}:${type}`;
                    let pending = reactors.get(key);
                    if (!pending) {
                        pending = requests.then(async () => {
                            if (run !== generation || reactors.get(key) !== pending) return [];
                            const response = await RestAPI.get<Reactor[]>({
                                url: `/channels/${channelId}/messages/${messageId}/reactions/${encodeURIComponent(name)}`,
                                query: { limit: 5, type },
                            });
                            return Array.isArray(response.body) ? response.body : [];
                        }).catch(() => {
                            setTimeout(() => {
                                if (reactors.get(key) === pending) reactors.delete(key);
                            }, 30000);
                            return [];
                        });
                        requests = pending.then(() => new Promise<void>(resolve => setTimeout(resolve, 250)));
                        reactors.set(key, pending);
                        if (reactors.size > 500) reactors.delete(reactors.keys().next().value!);
                    }
                    const users = await pending;
                    if (run !== generation || reactors.get(key) !== pending) return null;
                    if (!users.length) continue;
                    const children: Equicord.UiNode[] = [{ type: "text", text: (emoji.id ? `:${emoji.name}:` : emoji.name) + (type ? " (burst)" : "") }];
                    for (const user of users.slice(0, 5)) {
                        children.push({
                            type: "row", action: settings.store.clickableAvatars ? user.id : undefined,
                            children: [{
                                type: "avatar", size: 20, userId: user.id, name: user.global_name || user.username,
                                src: user.avatar ? `https://cdn.discordapp.com/avatars/${user.id}/${user.avatar}.webp?size=64` : undefined,
                            }],
                        });
                    }
                    if (total > users.length) children.push({ type: "text", text: `+${total - users.length}` });
                    rows.push({ type: "row", gap: 4, children });
                }
            }
            return rows;
        }, undefined, ({ action }) => {
            if (action && settings.store.clickableAvatars) openUserProfile?.(action);
        });
    },

    stop() {
        removeMessageAccessory("WhoReacted");
        reset();
    },

    gateway: {
        READY: reset,
        MESSAGE_REACTION_ADD(event) { change(event, 1); },
        MESSAGE_REACTION_REMOVE(event) { change(event, -1); },
        MESSAGE_REACTION_REMOVE_EMOJI(event) { change(event, 0); },
        MESSAGE_REACTION_REMOVE_ALL(event) { change(event, 0); },
    },
});
