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
        if (!message.referenced_message || message.message_reference?.type === 1) return null;
        const target = localDate(message.referenced_message.timestamp);
        if (!target) return null;
        const base = localDate(message.timestamp);
        const sameDay = base && base.toDateString() === target.toDateString();
        const time = [target.getHours(), target.getMinutes()].map(n => String(n).padStart(2, "0")).join(":");
        const full = target.toDateString() + " " + time;
        return { type: "text", text: "[" + (sameDay ? time : full) + "]", color: "muted", tooltip: full, size: 12 };
    },
});
