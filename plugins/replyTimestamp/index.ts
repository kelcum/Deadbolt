import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "ReplyTimestamp",
    description: "Shows a timestamp on replied-message previews",
    tags: ["Chat", "Appearance"],
    authors: [Devs.Kyuuhachi],
    isVencord: true,

    renderMessageDecoration({ message }) {
        const ref = message.message_reference;
        if (ref?.type === 1 || message.referenced_message === null) return null;
        const original = message.referenced_message ?? (ref?.message_id
            ? MessageStore.getMessage(ref.channel_id ?? message.channel_id, ref.message_id)
            : undefined);
        if (!original?.timestamp || original.deleted) return null;
        const sent = new Date(original.timestamp);
        if (!Number.isFinite(sent.getTime())) return null;
        const sameDay = sent.toDateString() === new Date(message.timestamp).toDateString();
        const label = sameDay
            ? `${String(sent.getHours()).padStart(2, "0")}:${String(sent.getMinutes()).padStart(2, "0")}`
            : sent.toLocaleString();
        return {
            type: "row", gap: 3,
            children: [
                { type: "icon", icon: "icons/Clock.svg", size: 12, color: "muted", tooltip: `Reply to ${sent.toLocaleString()}` },
                { type: "text", text: `[${label}]`, size: 12, color: "muted" },
            ],
        };
    },
});
