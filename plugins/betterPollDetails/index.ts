import { updateMessage } from "@api/MessageUpdater";
import { MessageStore, UserStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const nativeCounts = equicord.native.nativePollCounts?.() === true;

function handlePollVoteDelta(data: { channel_id?: string; message_id?: string; answer_id?: number; user_id?: string; }, delta: 1 | -1): void {
    if (typeof data?.channel_id !== "string" || typeof data?.message_id !== "string" || typeof data?.answer_id !== "number") return;
    const msg = MessageStore.getMessage(data.channel_id, data.message_id);
    if (!msg?.poll || !Array.isArray(msg.poll.answers)) return;

    const poll = JSON.parse(JSON.stringify(msg.poll));
    if (!poll.results) poll.results = { is_finalized: false, answer_counts: [] };
    if (!Array.isArray(poll.results.answer_counts)) poll.results.answer_counts = [];

    const isMe = typeof data.user_id === "string" && String(UserStore.getCurrentUser()?.id ?? "") === data.user_id;
    const existing = poll.results.answer_counts.find((c: any) => c?.id === data.answer_id);
    if (existing) {
        existing.count = Math.max(0, Number(existing.count ?? 0) + delta);
        if (isMe) existing.me_voted = delta > 0;
    } else if (delta > 0) {
        poll.results.answer_counts.push({ id: data.answer_id, count: 1, me_voted: isMe });
    }

    updateMessage(data.channel_id, data.message_id, { poll });
}

definePlugin({
    name: "BetterPollDetails",
    description: "Shows poll percentages and vote counts before voting or expiration without disabling the ability to vote",
    authors: [EquicordDevs.lethied],
    tags: ["Chat", "Utility"],

    renderMessageAccessory: nativeCounts ? undefined : ({ message }) => {
        const poll = message.poll ?? message.message_snapshots?.[0]?.message?.poll;
        if (!Array.isArray(poll?.answers)) return null;
        const counts = new Map<number, number>();
        for (const c of Array.isArray(poll.results?.answer_counts) ? poll.results.answer_counts : []) {
            if (typeof c?.id === "number" && Number.isSafeInteger(c.count) && c.count > 0) {
                counts.set(c.id, c.count);
            }
        }
        let total = 0;
        for (const answer of poll.answers) total += counts.get(answer?.answer_id) ?? 0;
        const rows: Equicord.UiNode[] = [];
        for (const ans of poll.answers) {
            if (typeof ans?.answer_id !== "number" || !ans.poll_media) continue;
            const { text, emoji } = ans.poll_media;
            const children: Equicord.UiNode[] = [];
            if (emoji?.id && /^\d+$/.test(emoji.id)) {
                children.push({
                    type: "image", size: 20, tooltip: emoji.name,
                    src: `https://cdn.discordapp.com/emojis/${emoji.id}.${emoji.animated ? "gif" : "webp"}?size=64`,
                });
            } else if (emoji?.name) {
                children.push({ type: "text", text: emoji.name });
            }
            if (typeof text === "string" && text) children.push({ type: "text", text });
            if (!children.length) continue;
            const n = counts.get(ans.answer_id) ?? 0;
            children.push({ type: "text", text: `${n} ${n === 1 ? "vote" : "votes"}, ${total > 0 ? Math.round((n / total) * 100) : 0}%`, color: "muted" });
            rows.push({ type: "row", gap: 6, align: "center", children });
        }
        return rows.length ? { type: "stack", gap: 2, children: rows } : null;
    },

    gateway: nativeCounts ? undefined : {
        MESSAGE_POLL_VOTE_ADD(data: any) {
            handlePollVoteDelta(data, 1);
        },
        MESSAGE_POLL_VOTE_REMOVE(data: any) {
            handlePollVoteDelta(data, -1);
        },
    },
});
