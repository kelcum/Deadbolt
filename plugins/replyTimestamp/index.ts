import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

function localDate(timestamp: unknown) {
    if (typeof timestamp !== "string") return;
    const date = new Date(timestamp);
    if (Number.isFinite(date.getTime())) return date;
}

definePlugin({
    name: "ReplyTimestamp",
    description: "Shows a timestamp on replied-message previews",
    tags: ["Chat", "Appearance"],
    authors: [Devs.Kyuuhachi],
    isVencord: true,

    renderMessageDecoration({ message }) {
        const ref = message.message_reference;
        if (message.referenced_message === null || ref?.type === 1) return null;
        const original = message.referenced_message
            ?? (ref?.message_id && MessageStore.getMessage(ref.channel_id ?? message.channel_id, ref.message_id));
        if (!original || original.deleted) return null;
        const target = localDate(original.timestamp);
        if (!target) return null;
        const base = localDate(message.timestamp);
        const sameDay = base && base.toDateString() === target.toDateString();
        const time = [target.getHours(), target.getMinutes()].map(n => String(n).padStart(2, "0")).join(":");
        const full = target.toDateString() + " " + time;
        return { type: "text", text: "[" + (sameDay ? time : full) + "]", color: "muted", tooltip: full, size: 12 };
    },
});
