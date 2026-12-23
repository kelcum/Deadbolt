import { dispatchGatewayEvent } from "@api/Gateway";
import { RestAPI } from "@api/RestAPI";
import { openModal } from "@utils/modal";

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

export function holdMessage(channelId: string, message: Equicord.OutgoingMessage, options: Equicord.SendMessageOptions) {
    if (!options.uploads.length && !options.stickerIds.length && !options.messageReference) {
        const { content, nonce } = message;
        setTimeout(() => {
            equicord.composer.setDraft(content);
            dispatchGatewayEvent("MESSAGE_DELETE", { id: nonce, channel_id: channelId });
        }, 0);
    }
    return { cancel: true };
}
