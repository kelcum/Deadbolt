import { messages } from "@api/Messages";
import { native } from "@api/Native";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

let removeBtn: (() => void) | undefined;

function preview(content?: string, channelId?: string) {
    if (!content || !channelId) return;
    messages.sendBotMessage(channelId, { content, author: stores.me() });
}

definePlugin({
    name: "PreviewMessage",
    description: "Lets you preview your message before sending it.",
    tags: ["Chat", "Utility"],
    authors: [Devs.Aria],

    start() {
        removeBtn = ui.chatButtons.add("preview-message", {
            chat: "any",
            icon: "icons/Eye.svg",
            tooltip: "Preview Message",
            color: "default",
            onClick: event => preview(native.readClipboard?.(), event.channelId),
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = undefined;
    },
});
