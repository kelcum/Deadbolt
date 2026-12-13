import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, native } = equicord;

let removePopover: (() => void) | null = null;

definePlugin({
    name: "QuickMention",
    description: "Adds a quick mention button to the message actions bar",
    tags: ["Chat", "Shortcuts"],
    authors: [{ name: "kemo", id: "715746190813298788" }],

    start() {
        removePopover = ui.messagePopover.add("quick-mention", {
            icon: "icons/At.svg",
            tooltip: "Quick Mention",
            label: "Quick Mention",
            color: "default",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const authorId = msg?.author?.id ?? event.userId;
                if (!authorId) {
                    native.showToast?.("QuickMention: could not load the selected message's author", "warning");
                    return;
                }
                const mention = `<@${authorId}> `;
                if (native.copyToClipboard?.(mention)) {
                    native.showToast?.(`Copied mention ${mention.trim()}`, "success");
                }
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },
});
