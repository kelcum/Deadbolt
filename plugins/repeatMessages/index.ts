import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function buildRepeatPayload(channelId: string, target: Record<string, any>, asReply: boolean): Record<string, any> | null {
    let content = typeof target.content === "string" ? target.content : "";
    const allAttachments: Array<{ filename: string; url: string; }> = [];

    if (Array.isArray(target.attachments)) {
        for (const a of target.attachments) {
            if (a?.url) allAttachments.push({ filename: String(a.filename || "attachment"), url: String(a.url) });
        }
    }

    const snapshots = target.message_snapshots ?? target.messageSnapshots;
    if (Array.isArray(snapshots)) {
        for (const snap of snapshots) {
            const snapAtts = snap?.message?.attachments;
            if (Array.isArray(snapAtts)) {
                for (const a of snapAtts) {
                    if (a?.url) allAttachments.push({ filename: String(a.filename || "attachment"), url: String(a.url) });
                }
            }
        }
    }

    if (allAttachments.length) {
        content += "\nAttachments:";
        for (const a of allAttachments) {
            content += `\n - ${a.filename} (${a.url})`;
        }
    }

    const rawStickers = target.sticker_items ?? target.stickerItems;
    const stickerIds: string[] = Array.isArray(rawStickers)
        ? rawStickers.map((s: any) => String(s?.id ?? "")).filter(Boolean)
        : [];

    if (!content.trim() && stickerIds.length === 0) return null;

    const body: Record<string, any> = {
        content,
        allowed_mentions: {
            parse: [],
            replied_user: false,
        },
    };
    if (asReply && target.id) {
        body.message_reference = { message_id: String(target.id), channel_id: channelId };
    }
    if (stickerIds.length) {
        body.sticker_ids = stickerIds;
    }
    return body;
}

definePlugin({
    name: "RepeatMessages",
    description: "Allows you to repeat messages quickly. If you hold shift while clicking the Repeat option, it will reply to the message.",
    tags: ["Chat"],
    authors: [
        { name: "✨Tolgchu✨", id: "329671025312923648" },
        { name: "thororen", id: "848339671629299742" },
    ],

    start() {
        const repeatTarget = (asReply: boolean) => async (event: Equicord.UiClickEvent) => {
            const channelId = event.channelId;
            if (!channelId) return;
            const target = await getContextMessage(event);
            const body = target ? buildRepeatPayload(channelId, target, asReply) : null;
            if (!body) {
                native.showToast?.("RepeatMessages: nothing repeatable on this message", "warning");
                return;
            }
            void RestAPI.post({ url: `/channels/${channelId}/messages`, body })
                .then(() => native.showToast?.(asReply ? "Repeated and replied to message" : "Repeated message", "success"))
                .catch(() => native.showToast?.("RepeatMessages: failed to send", "danger"));
        };
        cleanups.push(
            ui.contextMenus.add("message", {
                icon: "icons/Retry.svg",
                id: "vc-repeat",
                label: "Repeat",
                onClick: repeatTarget(false),
            }),
            ui.contextMenus.add("message", {
                icon: "icons/Retry.svg",
                id: "vc-repeat-reply",
                label: "Repeat and Reply",
                onClick: repeatTarget(true),
            }),
            ui.messagePopover.add("repeat-message", {
                icon: "icons/Retry.svg",
                tooltip: "Repeat Message",
                label: "Repeat",
                color: "default",
                onClick: repeatTarget(false),
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "repeat",
            description: "Re-send a cached message in this channel (add 'reply' to reply to it)",
            usage: "/repeat [messageId] [reply]",
            execute(ctx) {
                const msgId = ctx.args[0] && ctx.args[0] !== "reply" ? ctx.args[0] : "";
                const asReply = ctx.args.includes("reply");
                const recent = stores.messages(ctx.channelId, 20);
                const target = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : recent[recent.length - 1];
                const body = target ? buildRepeatPayload(ctx.channelId, target, asReply) : null;
                if (!body) {
                    messages.sendBotMessage(ctx.channelId, "RepeatMessages: no cached repeatable message found.");
                    return { cancel: true };
                }
                void RestAPI.post({ url: `/channels/${ctx.channelId}/messages`, body }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "RepeatMessages: failed to send repeated message.");
                });
                return { cancel: true };
            },
        },
    ],
});
