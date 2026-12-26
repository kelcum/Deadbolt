import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { isPluginEnabled } from "@api/PluginManager";
import { openUserProfile } from "@utils/native";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, Settings } from "@api/Settings";
import { ChannelStore, MessageStore, PermissionStore, RelationshipStore } from "@api/Stores";
import { Devs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { reactorAvatar, reactorRow, type Reactor } from "@utils/reactionUsers";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    clickableAvatars: {
        description: "Open profiles when clicking reactor avatars",
        type: OptionType.BOOLEAN,
        default: true,
    },
    reactionLimit: {
        description: "Only show for messages with at most this many reactions",
        type: OptionType.SLIDER,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 8,
    },
    reactorLimit: {
        description: "Only show for reactions with at most this many users who reacted (0 to always show)",
        type: OptionType.NUMBER,
        default: 0,
    },
    disableReadOnlyChannels: {
        description: "Disable showing for messages sent in channels that you cannot send messages, such as announcement channels",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

interface Reaction {
    emoji: { id?: string; name?: string; };
    count: number;
    count_details?: { normal: number; burst: number; };
}

let panel: Equicord.CustomModalHandle | undefined;

function choices(channelId: string, reactions?: Reaction[]) {
    if (!Array.isArray(reactions) || !reactions.length || reactions.length > settings.store.reactionLimit) return [];
    if (settings.store.disableReadOnlyChannels) {
        const channel = ChannelStore.getChannel(channelId);
        if (!channel || (channel.type !== 1 && channel.type !== 3 && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel))) return [];
    }
    const items: { key: string; label: string; type: number; count: number; }[] = [];
    for (const reaction of reactions) {
        const { emoji, count, count_details } = reaction;
        if (!emoji?.name || (settings.store.reactorLimit > 0 && count > settings.store.reactorLimit)) continue;
        const key = emoji.id ? emoji.name + ":" + emoji.id : emoji.name;
        const label = emoji.id ? ":" + emoji.name + ":" : emoji.name;
        const normal = count_details?.normal ?? count;
        if (normal > 0) items.push({ key, label, type: 0, count: normal });
        if (count_details?.burst) items.push({ key, label: "Super " + label, type: 1, count: count_details.burst });
    }
    return items;
}

type Item = ReturnType<typeof choices>[number];
let generation = 0;
let tail = Promise.resolve();
const cache = new Map<string, { until: number; result: Promise<Reactor[]> }>();

interface ReactionEvent {
    channel_id: string;
    message_id: string;
    user_id?: string;
    emoji?: { id?: string; name?: string };
    optimistic?: boolean;
    burst?: boolean;
    type?: number;
}

const observed = new Map<string, string>();

function timestamp(channel: string, message: string, item: Item, user: string) {
    if (!isPluginEnabled("ReactionTimestamps")) return;
    return observed.get([channel, message, item.type, item.key, user].join(":"));
}

function invalidate(event: ReactionEvent, added = false) {
    const { channel_id, message_id, emoji, user_id } = event;
    const prefix = channel_id + ":" + message_id + ":";
    for (const key of cache.keys()) if (key.startsWith(prefix)) cache.delete(key);
    if (event.optimistic) return;
    const name = emoji?.id ? emoji.name + ":" + emoji.id : emoji?.name;
    if (!user_id || !name) {
        for (const key of observed.keys()) {
            if (key.startsWith(prefix) && (!name || key.startsWith(prefix + "0:" + name + ":") || key.startsWith(prefix + "1:" + name + ":"))) observed.delete(key);
        }
        return;
    }
    const key = prefix + (event.burst || event.type === 1 ? 1 : 0) + ":" + name + ":" + user_id;
    if (!added) observed.delete(key);
    else if (isPluginEnabled("ReactionTimestamps") && !observed.has(key)) {
        observed.set(key, new Date().toLocaleString());
        if (observed.size > 2000) observed.delete(observed.keys().next().value!);
    }
}

function reactors(channelId: string, messageId: string, item: Item) {
    const key = [channelId, messageId, item.type, item.key, item.count].join(":");
    const cached = cache.get(key);
    if (cached && cached.until > Date.now()) return cached.result;
    const epoch = generation;
    const result: Promise<Reactor[]> = tail.then(async (): Promise<Reactor[]> => {
        if (generation !== epoch || cache.get(key)?.result !== result) return [];
        try {
            const { body } = await RestAPI.get<Reactor[]>({
                url: "/channels/" + channelId + "/messages/" + messageId + "/reactions/" + encodeURIComponent(item.key),
                query: { limit: 100, type: item.type },
            });
            return generation === epoch && cache.get(key)?.result === result && Array.isArray(body) ? body : [];
        } catch {
            return [];
        }
    });
    tail = result.then(() => {});
    if (cache.size >= 128) cache.delete(cache.keys().next().value!);
    cache.set(key, { until: Date.now() + 30000, result });
    return result;
}

async function bubbles(channelId: string, messageId: string, item: Item): Promise<Equicord.UiNode | null> {
    const users = await reactors(channelId, messageId, item);
    const hideBlocked = isPluginEnabled("NoBlockedMessages");
    const visible = users.filter(user => {
        if (!hideBlocked) return true;
        const rel = RelationshipStore.getRelationship(user.id);
        return rel?.type !== 2 && !(rel?.user_ignored && Settings.plugins.NoBlockedMessages?.alsoHideIgnoredUsers !== false);
    });
    if (!visible.length) return null;
    const key = [channelId, messageId, item.type, item.key].join(":");
    const avatars: Equicord.UiNode[] = visible.slice(0, 5).map(user => {
        const avatar = reactorAvatar(user, 22);
        return {
            type: "row", gap: 0, tooltip: [avatar.name, timestamp(channelId, messageId, item, user.id)].filter(Boolean).join(" · "),
            action: settings.store.clickableAvatars ? "user:" + user.id : undefined,
            children: [avatar],
        };
    });
    const children: Equicord.UiNode[] = [
        { type: "row", avatarOverlap: 6, gap: 0, children: avatars },
    ];
    const more = item.count - users.length + visible.length - avatars.length;
    if (more > 0) children.push({
        type: "row", action: key, children: [{ type: "text", text: "+" + more, color: "muted", size: 12 }],
    });
    return { type: "row", reactionKey: item.key, burst: !!item.type, gap: 4, children };
}

async function showReactors(channelId: string, messageId: string, selected: string) {
    if (panel) return;
    const message = MessageStore.getMessage(channelId, messageId);
    const item = choices(channelId, message?.reactions).find(row => row.type + ":" + row.key === selected);
    if (!item) return;
    const modal = openModal({
        title: "Who Reacted · " + item.label,
        body: { type: "text", text: "Loading reactions…" },
        onClose() { if (panel === modal) panel = undefined; },
    });
    if (!modal.native) return;
    panel = modal;
    try {
        const { body } = await RestAPI.get<Reactor[]>({
            url: "/channels/" + channelId + "/messages/" + messageId + "/reactions/" + encodeURIComponent(item.key),
            query: { limit: 100, type: item.type },
        });
        if (panel !== modal) return;
        if (!Array.isArray(body)) throw new Error();
        const children = body.map(user => reactorRow(user, settings.store.clickableAvatars, timestamp(channelId, messageId, item, user.id)));
        if (!children.length) children.push({ type: "text", text: "No reactions remain." });
        if (item.count > body.length && body.length === 100) {
            children.push({ type: "text", text: "Showing the first 100 users.", color: "muted" });
        }
        modal.update({ body: { type: "scroll", id: "reactors", height: 360, gap: 6, children } });
    } catch {
        if (panel === modal) modal.update({ body: { type: "text", text: "Could not load reactions.", color: "danger" } });
    }
}

definePlugin({
    name: "WhoReacted",
    description: "Renders the avatars of users who reacted to a message",
    tags: ["Reactions", "Chat", "Appearance"],
    authors: [Devs.Ven, Devs.KannaDev, Devs.newwares, Devs.paige, Devs.BioTomateDE],
    isVencord: true,
    settings,
    gateway: {
        MESSAGE_REACTION_ADD(event: ReactionEvent) { invalidate(event, true); },
        MESSAGE_REACTION_REMOVE: (event: ReactionEvent) => invalidate(event),
        MESSAGE_REACTION_REMOVE_ALL: (event: ReactionEvent) => invalidate(event),
        MESSAGE_REACTION_REMOVE_EMOJI: (event: ReactionEvent) => invalidate(event),
        READY() {
            generation++;
            cache.clear();
            observed.clear();
            panel?.close();
            panel = undefined;
        },
    },
    start() {
        addMessageAccessory("WhoReacted", async ({ channelId, messageId, message }) => {
            const items = choices(channelId, message.reactions);
            if (!items.length) return null;
            const groups = await Promise.all(items.map(item => bubbles(channelId, messageId, item)));
            const children = groups.filter((node): node is Equicord.UiNode => node !== null);
            return children.length ? { type: "row", gap: 0, children } : null;
        }, undefined, event => {
            if (event.action?.startsWith("user:")) {
                if (settings.store.clickableAvatars) openUserProfile?.(event.action.slice(5));
                return;
            }
            const [channelId, messageId, ...selection] = (event.action ?? "").split(":");
            if (channelId && messageId && selection.length) void showReactors(channelId, messageId, selection.join(":"));
        });
    },
    stop() {
        generation++;
        cache.clear();
        observed.clear();
        tail = Promise.resolve();
        removeMessageAccessory("WhoReacted");
        panel?.close();
        panel = undefined;
    },
});
