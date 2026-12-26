import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { DraftStore, DraftType, MessageStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const cycles = new Map<string, { index: number; draft: string; }>();

function sentHere(channelId: string) {
    const me = UserStore.getCurrentUser()?.id;
    const texts: string[] = [];
    for (const message of MessageStore.getMessages(channelId).sort((a, b) => (BigInt(a.id) < BigInt(b.id) ? -1 : 1))) {
        const text = message.content?.trim();
        if (message.author?.id === me && text && texts[0] !== text) texts.unshift(text);
    }
    return texts;
}

function onKeyDown(e: KeyboardEvent) {
    if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return;
    if (!(e.chatInputFocused ?? e.textInputFocused)) return;
    const channelId = SelectedChannelStore.getChannelId();
    if (!channelId) return;

    const sent = sentHere(channelId);
    const cycle = cycles.get(channelId) ?? { index: -1, draft: DraftStore.getDraft(channelId, DraftType.ChannelMessage) };
    if (!sent.length || (e.key === "ArrowDown" && cycle.index < 0)) return;

    e.preventDefault();
    cycle.index = e.key === "ArrowUp" ? Math.min(cycle.index + 1, sent.length - 1) : cycle.index - 1;

    if (cycle.index < 0) {
        cycles.delete(channelId);
        equicord.composer.setDraft(cycle.draft);
    } else {
        cycles.set(channelId, cycle);
        equicord.composer.setDraft(sent[cycle.index]);
    }
}

definePlugin({
    name: "SentHistory",
    description: "Press Alt+Up and Alt+Down in the message box to cycle through what you sent in this chat. Alt+Down past the newest brings your draft back.",
    tags: ["Chat", "Shortcuts"],
    authors: [DeadboltDevs.K3],

    gateway: {
        MESSAGE_CREATE({ channel_id, author }: { channel_id: string; author: { id: string; }; }) {
            if (author.id === UserStore.getCurrentUser()?.id) cycles.delete(channel_id);
        },
        "equicord:channel-select"() {
            cycles.clear();
        },
    },

    start() {
        addKeyListener("keydown", onKeyDown);
    },

    stop() {
        removeKeyListener("keydown", onKeyDown);
        cycles.clear();
    }
});
