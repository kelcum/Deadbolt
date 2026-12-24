import { addChatBarButton, removeChatBarButton } from "@api/ChatButtons";
import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { MessageStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

import { hiddenBy, shareHidden } from "../shared/hiddenMessages";

const ID = "UserFilter";

let filter: { channelId: string; userId: string; } | null = null;
const hidden = new Set<string>();
let removeButton: (() => void) | undefined;

function hide(message: Record<string, any>) {
    const author = message.author?.id;
    if (!filter || message.channel_id !== filter.channelId || !author || author === filter.userId || hidden.has(message.id)) return;
    hidden.add(message.id);
    updateMessage(message.channel_id, message.id, { __equicordHidden: true });
    shareHidden(ID, hidden);
}

function syncButton(channelId: string | null) {
    removeButton?.();
    removeButton = undefined;
    if (!filter || channelId !== filter.channelId) return;
    removeButton = addChatBarButton("user-filter", {
        chat: "main",
        icon: "icons/Eye.svg",
        active: true,
        tooltip: `Showing only ${UserStore.getUser(filter.userId)?.username ?? "one person"}. Click to show everyone.`,
        onClick: () => setFilter(null),
    });
}

async function setFilter(next: typeof filter) {
    const keep = await hiddenBy("HideMessages");
    const channelId = filter?.channelId;
    filter = null;
    removeMessageAccessory(ID);
    if (channelId) {
        for (const id of hidden) if (!keep.has(id)) updateMessage(channelId, id, { __equicordHidden: false });
    }
    hidden.clear();
    shareHidden(ID, hidden);
    filter = next;
    syncButton(SelectedChannelStore.getChannelId());
    if (!next) return;
    MessageStore.getMessages(next.channelId).forEach(hide);
    addMessageAccessory(ID, ({ message }) => {
        hide(message);
        return null;
    });
}

definePlugin({
    name: ID,
    description: "Right click someone to show only their messages in the open channel. Click the filter button in the chat bar to show everyone again.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        "user-context": (children, { userId }) => {
            const channelId = SelectedChannelStore.getChannelId();
            if (!userId || !channelId) return;
            const active = filter?.channelId === channelId && filter.userId === userId;
            children.push([{
                id: "vc-userfilter",
                label: active ? "Show Everyone's Messages" : "Show Only Their Messages",
                onClick: () => setFilter(active ? null : { channelId, userId }),
            }]);
        },
    },

    gateway: {
        MESSAGE_CREATE: hide,
        "equicord:channel-select": ({ channelId }: { channelId: string; }) => syncButton(channelId),
    },

    start() {
        shareHidden(ID, hidden);
    },

    stop() {
        setFilter(null);
    },
});
