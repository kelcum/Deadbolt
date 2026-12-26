import { addChatBarButton } from "@api/ChatButtons";
import { sendBotMessage } from "@api/Commands";
import { DraftStore, DraftType, SelectedChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

let removeBtn: (() => void) | undefined;
let activeChannel: string | undefined;

function preview(channelId = SelectedChannelStore.getChannelId()) {
    const content = channelId && DraftStore.getDraft(channelId, DraftType.ChannelMessage);
    if (!content) return;
    sendBotMessage(channelId, { content, author: UserStore.getCurrentUser() });
}

function setVisible(visible: boolean) {
    if (visible === !!removeBtn) return;
    if (!visible) {
        removeBtn?.();
        removeBtn = undefined;
        return;
    }
    removeBtn = addChatBarButton("preview-message", {
        chat: "main",
        icon: "icons/Eye.svg",
        tooltip: "Preview Message",
        color: "default",
        onClick: event => preview(event.channelId),
    });
}

function selectChannel(channelId?: string) {
    activeChannel = channelId;
    setVisible(!!channelId && DraftStore.getDraft(channelId, DraftType.ChannelMessage).length > 0);
}

definePlugin({
    name: "PreviewMessage",
    description: "Lets you preview your message before sending it.",
    tags: ["Chat", "Utility"],
    authors: [Devs.Aria],
    isVencord: true,

    start() {
        selectChannel(SelectedChannelStore.getChannelId() ?? undefined);
    },

    stop() {
        setVisible(false);
    },

    gateway: {
        "equicord:channel-select"({ channelId }: { channelId?: string; }) {
            selectChannel(channelId);
        },
        "equicord:draft-change"({ channelId, draft }: { channelId: string; draft: string; }) {
            if (activeChannel && activeChannel !== channelId) return;
            setVisible(draft.length > 0);
        },
    },
});
