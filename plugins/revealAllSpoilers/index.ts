import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { getDebugInfo } from "@utils/native";
import definePlugin from "@utils/types";

const mac = getDebugInfo?.()?.os === "macos";
const revealed = new Map<string, string>();

function spoilers(content: unknown) {
    if (typeof content !== "string" || !content.includes("||")) return [];
    const parts: string[] = [];
    for (const match of content.matchAll(/\\[\s\S]|`{3}[\s\S]*?(?:`{3}|$)|`[^`\n]*`|\|\|((?:\\[\s\S]|[^\\|]|\|(?!\|))+?)\|\|/g)) {
        if (match[1]) parts.push(match[1]);
    }
    return parts;
}

function reset() {
    if (!revealed.size) return;
    revealed.clear();
    refreshMessageAccessories();
}

definePlugin({
    name: "RevealAllSpoilers",
    description: "Ctrl-click a message to reveal its text spoilers. Hold Shift to include loaded messages.",
    tags: ["Accessibility", "Chat", "Shortcuts", "Utility"],
    authors: [Devs.whqwert],
    isVencord: true,

    start() {
        addMessageAccessory("RevealAllSpoilers", ({ message, messageId }) => {
            if (!revealed.has(messageId) || revealed.get(messageId) !== message.content) return null;
            const children = spoilers(message.content).map(text => ({ type: "text" as const, text }));
            return children.length ? { type: "stack", gap: 4, children } : null;
        });
    },

    onMessageClick(message, channel, event) {
        if (!(mac ? event.metaKey : event.ctrlKey) || event.button !== 0 || event.altKey || event.defaultPrevented) return;
        if (!spoilers(message.content).length) return;
        if (event.shiftKey) {
            for (const row of MessageStore.getMessages(channel.id, 100)) {
                if (!row.deleted && spoilers(row.content).length) revealed.set(row.id, row.content);
            }
            revealed.set(message.id, message.content);
            refreshMessageAccessories();
        } else {
            if (!revealed.delete(message.id)) revealed.set(message.id, message.content);
            refreshMessageAccessories(message.id);
        }
        event.preventDefault();
        event.stopPropagation();
    },

    gateway: {
        READY: reset,
        "equicord:channel-select": reset,
        MESSAGE_DELETE({ id }: { id: string }) { revealed.delete(id); },
        MESSAGE_UPDATE({ id, content }: { id: string; content?: string }) {
            if (content !== undefined && revealed.delete(id)) refreshMessageAccessories(id);
        },
    },

    stop() {
        revealed.clear();
        removeMessageAccessory("RevealAllSpoilers");
    },
});
