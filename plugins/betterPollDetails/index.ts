const { definePlugin, stores, messages, ui, native, RestAPI } = equicord;

const SUFFIX_RE = /\s*\(\d+ votes?, \d+%\)$/;
let removeMenu: (() => void) | null = null;

function stripSuffix(text: string): string {
    return text.replace(SUFFIX_RE, "");
}

function enrichPoll(msg: Record<string, any>): boolean {
    const poll = msg?.poll;
    let changed = false;
    if (poll && Array.isArray(poll.answers)) {
        const answerCounts = Array.isArray(poll.results?.answer_counts) ? poll.results.answer_counts : [];
        const counts = new Map<number, number>();
        let total = 0;
        for (const c of answerCounts) {
            if (typeof c?.id === "number" && typeof c?.count === "number") {
                counts.set(c.id, c.count);
                total += c.count;
            }
        }

        for (const ans of poll.answers) {
            const rawText = ans?.poll_media?.text;
            if (typeof ans?.answer_id !== "number" || typeof rawText !== "string") continue;
            const base = stripSuffix(rawText);
            const n = counts.get(ans.answer_id) ?? 0;
            const nextText = total > 0
                ? `${base} (${n} ${n === 1 ? "vote" : "votes"}, ${Math.round((n / total) * 100)}%)`
                : base;
            if (nextText !== rawText) {
                ans.poll_media.text = nextText;
                changed = true;
            }
        }
    }

    if (Array.isArray(msg?.message_snapshots)) {
        for (const snap of msg.message_snapshots) {
            if (snap?.message && enrichPoll(snap.message)) {
                changed = true;
            }
        }
    }
    return changed;
}

function handlePollVoteDelta(data: { channel_id?: string; message_id?: string; answer_id?: number; user_id?: string; }, delta: 1 | -1): void {
    if (typeof data?.channel_id !== "string" || typeof data?.message_id !== "string" || typeof data?.answer_id !== "number") return;
    const msg = stores.message(data.channel_id, data.message_id);
    if (!msg?.poll || !Array.isArray(msg.poll.answers)) return;

    const poll = JSON.parse(JSON.stringify(msg.poll));
    if (!poll.results) poll.results = { is_finalized: false, answer_counts: [] };
    if (!Array.isArray(poll.results.answer_counts)) poll.results.answer_counts = [];

    const isMe = typeof data.user_id === "string" && String(stores.me()?.id ?? "") === data.user_id;
    const existing = poll.results.answer_counts.find((c: any) => c?.id === data.answer_id);
    if (existing) {
        existing.count = Math.max(0, Number(existing.count ?? 0) + delta);
        if (isMe) existing.me_voted = delta > 0;
    } else if (delta > 0) {
        poll.results.answer_counts.push({ id: data.answer_id, count: 1, me_voted: isMe });
    }

    if (enrichPoll({ poll })) {
        messages.updateMessage(data.channel_id, data.message_id, { poll });
    }
}

definePlugin({
    name: "BetterPollDetails",
    description: "Shows poll percentages and vote counts before voting or expiration without disabling the ability to vote",
    authors: [{ name: "lethied", id: "892246841016590386" }],
    tags: ["Chat", "Utility"],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-better-poll-details",
            label: "View Poll Details",
            icon: "icons/Polls.svg",
            async onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("BetterPollDetails: no message selected.", "warning");
                    return;
                }
                let msg = stores.message(event.channelId, event.messageId);
                if (!msg?.poll) {
                    try {
                        const res = await RestAPI.get<Record<string, any>[]>({
                            url: `/channels/${event.channelId}/messages`,
                            query: { around: event.messageId, limit: 1 },
                        });
                        if (res.ok && Array.isArray(res.body)) {
                            msg = res.body.find(m => m?.id === event.messageId);
                        }
                    } catch { }
                }
                const poll = msg?.poll;
                if (!poll || !Array.isArray(poll.answers)) {
                    native.showToast?.("BetterPollDetails: this message is not a poll.", "info");
                    return;
                }
                const answerCounts: any[] = Array.isArray(poll.results?.answer_counts) ? poll.results.answer_counts : [];
                const counts = new Map<number, number>();
                let total = 0;
                for (const c of answerCounts) {
                    if (typeof c?.id === "number" && typeof c?.count === "number") {
                        counts.set(c.id, c.count);
                        total += c.count;
                    }
                }
                const lines = poll.answers.map((ans: any, i: number) => {
                    const label = stripSuffix(String(ans?.poll_media?.text ?? `Option ${i + 1}`));
                    const n = counts.get(ans?.answer_id) ?? 0;
                    const pct = total > 0 ? Math.round((n / total) * 100) : 0;
                    return `${i + 1}. ${label} — ${n} ${n === 1 ? "vote" : "votes"} (${pct}%)`;
                });
                const expiry = poll.expiry ? `\nEnds: ${new Date(poll.expiry).toLocaleString()}` : "";
                ui.modals.alert(
                    String(poll.question?.text || "Poll Details"),
                    `Total votes: ${total}${expiry}\n\n${lines.join("\n")}`,
                );
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (enrichPoll(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (enrichPoll(msg)) return msg;
        },
    },

    gateway: {
        MESSAGE_POLL_VOTE_ADD(data: any) {
            handlePollVoteDelta(data, 1);
        },
        MESSAGE_POLL_VOTE_REMOVE(data: any) {
            handlePollVoteDelta(data, -1);
        },
    },
});
