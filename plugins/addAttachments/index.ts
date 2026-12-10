import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, RestAPI, messages, native } = equicord;

const MESSAGE_TYPE_DEFAULT = 0;
const MESSAGE_TYPE_REPLY = 19;
const MESSAGE_FLAG_IS_VOICE_MESSAGE = 1 << 13;
const MAX_ATTACHMENTS = 10;

const cleanups: (() => void)[] = [];

function pluralise(count: number, word: string): string {
    return `${count} ${word}${count === 1 ? "" : "s"}`;
}

function canAddAttachments(msg: Record<string, any> | undefined, meId: string | undefined): { ok: boolean; reason?: string; } {
    if (!msg || !meId) {
        return { ok: false, reason: "Select a message to attach a file to." };
    }
    if (String(msg.author?.id ?? "") !== String(meId)) {
        return { ok: false, reason: "You can only add attachments to your own messages." };
    }
    const type = typeof msg.type === "number" ? msg.type : MESSAGE_TYPE_DEFAULT;
    if (type !== MESSAGE_TYPE_DEFAULT && type !== MESSAGE_TYPE_REPLY) {
        return { ok: false, reason: "You cannot add attachments to this message type." };
    }
    if (typeof msg.flags === "number" && (msg.flags & MESSAGE_FLAG_IS_VOICE_MESSAGE) !== 0) {
        return { ok: false, reason: "You cannot add attachments to voice messages." };
    }
    const existingCount = Array.isArray(msg.attachments) ? msg.attachments.length : 0;
    if (existingCount >= MAX_ATTACHMENTS) {
        return { ok: false, reason: "You cannot add more attachments to this message." };
    }
    return { ok: true };
}

async function resolveTargetMessage(event: Equicord.UiClickEvent): Promise<{ channelId: string; messageId: string; msg?: Record<string, any>; } | null> {
    const channelId = event.channelId;
    if (!channelId) return null;

    const meId = stores.me()?.id;
    let messageId = event.messageId;
    let msg = messageId ? await getContextMessage({ channelId, messageId }) : undefined;

    if (!msg && !messageId && meId) {
        const recent = stores.messages(channelId, 25);
        for (let i = recent.length - 1; i >= 0; i--) {
            if (String(recent[i]?.author?.id ?? "") === String(meId)) {
                msg = recent[i];
                messageId = String(msg.id ?? "");
                break;
            }
        }
    }

    if (!messageId) return null;
    return { channelId, messageId, msg };
}

async function handleAddAttachments(event: Equicord.UiClickEvent): Promise<void> {
    const target = await resolveTargetMessage(event);
    const meId = stores.me()?.id;
    if (!target) {
        native.showToast?.("Select one of your messages to add attachments to.", "warning");
        return;
    }

    const check = canAddAttachments(target.msg, meId);
    if (!check.ok) {
        native.showToast?.(check.reason ?? "Cannot add attachments to this message.", "critical");
        return;
    }

    const { channelId, messageId, msg } = target;
    const existingCount = Array.isArray(msg?.attachments) ? msg.attachments.length : 0;
    const remaining = MAX_ATTACHMENTS - existingCount;
    const clip = (native.readClipboard?.() ?? "").trim();
    const urls = clip
        .split(/\s+/)
        .map(s => s.trim())
        .filter(Boolean);

    if (urls.length === 0 || !urls.every(u => /^https?:\/\/\S+$/i.test(u))) {
        ui.modals.alert(
            "Add Attachments",
            `This message currently has ${existingCount}/${MAX_ATTACHMENTS} attachment(s) (${remaining} slot(s) remaining).\nCopy one or more attachment URLs (https://...) to your clipboard, then trigger Add Attachments to append them to this message.`,
        );
        return;
    }

    if (urls.length > remaining) {
        if (remaining <= 0) {
            native.showToast?.("You cannot add more attachments to this message.", "critical");
        } else {
            native.showToast?.(`You can only add ${pluralise(remaining, "more attachment")} to this message.`, "critical");
        }
        return;
    }

    const joinedUrls = urls.join("\n");
    const currentContent = typeof msg?.content === "string" ? msg.content : "";
    const nextContent = currentContent ? `${currentContent}\n${joinedUrls}` : joinedUrls;
    ui.modals.confirm({
        title: "Add Attachments",
        body: `Append ${pluralise(urls.length, "attachment link")} to message ${messageId}?\n\n${joinedUrls}`,
        confirmText: urls.length === 1 ? "Add Attachment" : "Add Attachments",
        onConfirm() {
            void RestAPI.patch({
                url: `/channels/${channelId}/messages/${messageId}`,
                body: { content: nextContent },
            })
                .then(() => {
                    messages.updateMessage(channelId, messageId, { content: nextContent });
                    native.showToast?.(`${urls.length === 1 ? "Attachment" : "Attachments"} added successfully!`, "success");
                })
                .catch(() => {
                    native.showToast?.("Failed to edit message with attachment link.", "danger");
                });
        },
    });
}

definePlugin({
    name: "AddAttachments",
    description: "Allows you to add new attachments while editing messages",
    authors: [{ name: "Lumap", id: "585278686291427338" }],

    start() {
        cleanups.push(
            ui.messagePopover.add("add-attachments", {
                icon: "icons/Upload.svg",
                tooltip: "Add Attachments",
                label: "Add Attachments",
                color: "default",
                onClick(event) {
                    void handleAddAttachments(event);
                },
            }),
            ui.chatButtons.add("add-attachments", {
                icon: "icons/Upload.svg",
                tooltip: "Add Attachments",
                label: "Add Attachments",
                color: "default",
                onClick(event) {
                    void handleAddAttachments(event);
                },
            }),
            ui.contextMenus.add("message", {
                icon: "icons/Upload.svg",
                id: "vc-add-attachments",
                label: "Add Attachments",
                onClick(event) {
                    void handleAddAttachments(event);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
