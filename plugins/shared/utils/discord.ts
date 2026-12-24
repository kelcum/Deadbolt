import { dispatchGatewayEvent } from "@api/Gateway";
import { RestAPI } from "@api/RestAPI";
import { ChannelStore, SelectedChannelStore } from "@api/Stores";
import { confirmAction, openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";

export async function openInviteModal(code: string): Promise<boolean> {
    if (!/^[a-zA-Z0-9_-]+$/.test(code)) throw new Error("Invalid invite code.");
    const url = `/invites/${code}`;
    const { body } = await RestAPI.get<{ guild?: { name: string; }; }>({ url });
    const name = body?.guild?.name;
    if (!name) throw new Error("Invalid server invite.");

    return new Promise((resolve, reject) => {
        let pending = false;
        const modal = openModal({
            title: "Server invite",
            size: "sm",
            body: { type: "text", text: `You've been invited to join ${name}.` },
            footer: [
                { label: "Cancel", action: "cancel", variant: "secondary" },
                { label: "Accept Invite", action: "accept", variant: "primary" },
            ],
            onAction(action) {
                if (pending) return;
                pending = true;
                modal.close();
                if (action === "accept") {
                    RestAPI.post({ url, body: {} }).then(() => resolve(true), reject);
                } else {
                    resolve(false);
                }
            },
            onClose() {
                if (!pending) resolve(false);
            },
        });
        if (!modal.native) reject(new Error("Could not open the invite."));
    });
}

export function insertTextIntoChatInputBox(text: string) {
    equicord.composer.insertText(text);
}

export function holdMessage(channelId: string, message: Equicord.OutgoingMessage, options: Equicord.SendMessageOptions, ask?: { title: string; why: string; }) {
    const { content, nonce, flags, tts, messageReference } = message;
    const { uploads, stickerIds } = options;
    const extras = !!(uploads.length || stickerIds.length || messageReference);
    const removeFailed = () => dispatchGatewayEvent("MESSAGE_DELETE", { id: nonce, channel_id: channelId });

    setTimeout(() => {
        if (SelectedChannelStore.getChannelId() !== channelId) return;
        const draft = equicord.composer.getDraft(channelId);
        if (draft && draft !== content) return;
        equicord.composer.setDraft(content);
        if (!extras) removeFailed();
    }, 0);

    if (extras && ask) confirmAction({
        title: ask.title,
        body: `${ask.why} Send anyway keeps your reply, files and stickers.`,
        confirmText: "Send anyway",
        onConfirm() {
            RestAPI.post({
                url: `/channels/${channelId}/messages`,
                body: {
                    content,
                    flags,
                    tts: !!tts,
                    attachments: uploads.map(upload => ({ ...upload }) as Equicord.Json),
                    sticker_ids: stickerIds,
                    ...(messageReference && { message_reference: messageReference, allowed_mentions: { parse: ["users", "roles", "everyone"], replied_user: false } }),
                },
            }).then(() => {
                removeFailed();
                if (SelectedChannelStore.getChannelId() === channelId && equicord.composer.getDraft(channelId) === content) equicord.composer.setDraft("");
            }, () => showToast?.("Could not send the message.", "critical"));
        },
    });
    return { cancel: true };
}

export async function ensureDm(userId: string): Promise<string> {
    const existing = ChannelStore.getChannels().find(c => c.type === 1 && (c.recipients?.[0]?.id ?? c.recipient_ids?.[0]) === userId);
    if (existing) return existing.id;
    const { body } = await RestAPI.post<{ id: string; }>({ url: "/users/@me/channels", body: { recipient_id: userId } });
    return body.id;
}

export function openDm(userId: string) {
    ensureDm(userId).then(id => openChannel?.(id), () => showToast?.("Could not open the DM.", "critical"));
}
