import { updateMessage } from "@api/MessageUpdater";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const pendingPins = new Set<string>();

definePlugin({
    name: "PinIcon",
    description: "Adds a pin icon to pinned messages",
    tags: ["Appearance", "Chat"],
    authors: [Devs.iamme],

    renderMessageDecoration({ message }) {
        if (typeof message.pinned === "boolean") pendingPins.delete(message.id);
        return (message.pinned ?? pendingPins.has(message.id)) ? { type: "icon", icon: "icons/Pin.svg", size: 16 } : null;
    },

    stop() {
        pendingPins.clear();
    },

    gateway: {
        READY() {
            pendingPins.clear();
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (typeof data?.pinned !== "boolean" || !data.channel_id || !data.id) return;
            pendingPins.delete(data.id);
            if (data.pinned) {
                pendingPins.add(data.id);
                if (pendingPins.size > 512) pendingPins.delete(pendingPins.values().next().value!);
            }
            updateMessage(data.channel_id, data.id);
        },
        MESSAGE_DELETE(data: { id: string }) {
            pendingPins.delete(data.id);
        },
    },
});
