import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

type Message = Record<string, any>;

const FORWARD = 1;

const settings = definePluginSettings({
    maxDepth: {
        type: OptionType.SLIDER,
        description: "How many earlier messages to follow up the chain at most.",
        markers: [5, 10, 25, 50, 100],
        default: 25,
    },
    showReplies: {
        type: OptionType.BOOLEAN,
        description: "Also show the loaded replies that came after the message.",
        default: true,
    },
});

function parentOf({ message_reference, channel_id }: Message) {
    if (!message_reference?.message_id || message_reference.type === FORWARD) return;
    return { channelId: message_reference.channel_id ?? channel_id, id: message_reference.message_id };
}

async function getMessage(channelId: string, id: string): Promise<Message | undefined> {
    const loaded = MessageStore.getMessage(channelId, id);
    if (loaded) return loaded;
    const { body } = await RestAPI.get<Message[]>({ url: `/channels/${channelId}/messages`, query: { limit: 1, around: id } });
    return body.find(m => m.id === id);
}

async function getAncestors(message: Message) {
    const list: Message[] = [];
    let ref = parentOf(message);
    while (ref && list.length < settings.store.maxDepth) {
        const parent = await getMessage(ref.channelId, ref.id).catch(() => undefined);
        if (!parent) return { list, broken: true };
        list.unshift(parent);
        ref = parentOf(parent);
    }
    return { list, broken: false };
}

function getLoadedReplies(message: Message) {
    const ids = new Set([message.id]);
    return [...MessageStore.getMessages(message.channel_id)]
        .sort((a, b) => timestampFromSnowflake(a.id) - timestampFromSnowflake(b.id))
        .filter(m => {
            const parent = parentOf(m);
            if (!parent || !ids.has(parent.id)) return false;
            ids.add(m.id);
            return true;
        });
}

async function openChain(message: Message) {
    const replies = settings.store.showReplies ? getLoadedReplies(message) : [];
    let ancestors: Awaited<ReturnType<typeof getAncestors>> | undefined;

    const note = (text: string): Equicord.UiNode => ({ type: "text", text, size: 14, color: "muted" });
    const entry = (m: Message): Equicord.UiNode => ({
        type: "card",
        bordered: m === message,
        padding: 12,
        children: [{
            type: "row",
            gap: 12,
            align: "center",
            children: [
                { type: "avatar", userId: m.author.id, name: m.author.username, size: 32 },
                {
                    type: "stack",
                    gap: 4,
                    flexGrow: 1,
                    children: [
                        { type: "text", text: `${m.author.global_name ?? m.author.username}, ${fromNow(timestampFromSnowflake(m.id))}`, weight: 600 },
                        { type: "markdown", text: m.content || "Attachment, embed or sticker" },
                    ],
                },
                { type: "button", id: `chain-jump-${m.id}`, label: "Jump", action: `jump:${m.channel_id}:${m.id}` },
            ],
        }],
    });
    const body = (): Equicord.UiNode => ({
        type: "scroll",
        maxHeight: 480,
        gap: 8,
        children: [
            ...(ancestors ? [] : [note("Loading earlier messages...")]),
            ...(ancestors?.broken ? [note("The chain starts with a message that was deleted or can't be loaded.")] : []),
            ...(ancestors?.list ?? []).map(entry),
            entry(message),
            ...(replies.length ? [note("Replies")] : []),
            ...replies.map(entry),
        ],
    });

    const modal = openModal({
        title: "Reply chain",
        size: "lg",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction(action) {
            modal.close();
            const [kind, channelId, messageId] = action.split(":");
            if (kind === "jump") openChannel?.(channelId, ChannelStore.getChannel(channelId)?.guild_id, messageId);
        },
    });
    ancestors = await getAncestors(message);
    modal.update({ body: body() });
}

definePlugin({
    name: "ReplyChainView",
    description: "Shows a message's whole reply chain, from the first message down to its replies, in one window.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    messagePopoverButton: {
        icon: "icons/Transcript.svg",
        render(message) {
            if (!parentOf(message) && !getLoadedReplies(message).length) return null;
            return {
                label: "View Reply Chain",
                icon: "icons/Transcript.svg",
                onClick() {
                    openChain(MessageStore.getMessage(message.channel_id, message.id) ?? message);
                },
            };
        },
    },
});
