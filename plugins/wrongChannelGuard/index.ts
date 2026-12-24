import { definePluginSettings } from "@api/Settings";
import { ChannelStore, DraftStore, DraftType, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { holdMessage } from "@utils/discord";
import { showAlert } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    windowSeconds: {
        type: OptionType.NUMBER,
        description: "How many seconds after opening a chat a send still gets checked.",
        default: 15,
    },
    staleDrafts: {
        type: OptionType.BOOLEAN,
        description: "Warn when the message is an old draft that was already waiting in the chat you just opened.",
        default: true,
    },
    typingElsewhere: {
        type: OptionType.BOOLEAN,
        description: "Warn when you were typing in another chat right before switching.",
        default: true,
    },
});

const TYPING_LOOKBACK_MS = 30_000;
const CONFIRM_WINDOW_MS = 15_000;
const DM = 1;
const GROUP_DM = 3;

let currentChannelId: string | null = null;
let arrivedAt = 0;
let arrivalDraft = "";
let typedBeforeArrival: { channelId: string; at: number; } | null = null;
let lastTyped: { channelId: string; at: number; } | null = null;
const armed = new Map<string, number>();
const drafts = new Map<string, string>();

function reset() {
    currentChannelId = SelectedChannelStore.getChannelId();
    arrivedAt = 0;
    arrivalDraft = "";
    typedBeforeArrival = null;
    lastTyped = null;
    armed.clear();
    drafts.clear();
    for (const { channelId, draft } of DraftStore.getDrafts()) drafts.set(channelId, draft);
}

function chatLabel(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "another chat";
    if (channel.type === DM) {
        const user = UserStore.getUser(String(channel.recipients?.[0]?.id ?? channel.recipient_ids?.[0] ?? ""));
        return user ? `your DM with ${user.global_name ?? user.username}` : "a DM";
    }
    if (channel.type === GROUP_DM) return channel.name ? `the group chat ${channel.name}` : "a group chat";
    return `#${channel.name}`;
}

function reason(channelId: string, content: string) {
    if (channelId !== currentChannelId || Date.now() - arrivedAt > settings.store.windowSeconds * 1000) return null;

    const { staleDrafts, typingElsewhere } = settings.store;
    if (staleDrafts && arrivalDraft && content.includes(arrivalDraft))
        return "This message was already sitting in this chat's text box from earlier, so it may not be what you meant to send now.";

    if (typingElsewhere && typedBeforeArrival && typedBeforeArrival.channelId !== channelId && arrivedAt - typedBeforeArrival.at < TYPING_LOOKBACK_MS)
        return `You were typing in ${chatLabel(typedBeforeArrival.channelId)} a moment before switching here.`;

    return null;
}

definePlugin({
    name: "WrongChannelGuard",
    description: "Holds back a message sent right after switching chats when it looks meant for somewhere else, and sends it if you press send again.",
    tags: ["Utility", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        READY: reset,
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            if (channelId === currentChannelId) return;
            currentChannelId = channelId;
            arrivedAt = Date.now();
            arrivalDraft = DraftStore.getDraft(channelId, DraftType.ChannelMessage).trim();
            typedBeforeArrival = lastTyped;
        },
        "equicord:draft-change"({ channelId, draft }: { channelId: string; draft: string; }) {
            if ((drafts.get(channelId) ?? "") === draft) return;
            drafts.set(channelId, draft);
            if (draft.trim()) lastTyped = { channelId, at: Date.now() };
        },
    },

    onBeforeMessageSend(channelId, message, options) {
        const content = message.content.trim();
        const why = content && reason(channelId, content);
        if (!why) return;

        const now = Date.now();
        const key = `${channelId}:${content}`;
        const expires = armed.get(key) ?? 0;
        armed.delete(key);
        if (expires > now) return;

        if (armed.size >= 100) armed.clear();
        armed.set(key, now + CONFIRM_WINDOW_MS);
        showAlert("Right chat?", `You just switched to ${chatLabel(channelId)}. ${why} If this is the right place, press send again within 15 seconds.`);
        return holdMessage(channelId, message, options, { title: "Right chat?", why: `You just switched to ${chatLabel(channelId)}. ${why}` });
    },

    start: reset,
});
