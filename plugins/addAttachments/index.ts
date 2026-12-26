import { addChatBarButton, updateChatBarButton } from "@api/ChatButtons";
import { pickFiles } from "@api/Files";
import { RestAPI } from "@api/RestAPI";
import { ChannelStore, MessageStore, PermissionStore, UserStore } from "@api/Stores";
import { Devs, PermissionsBits } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

type AttachmentFile = { name: string; bytes: Uint8Array; };
type UploadSlot = { id: string | number; upload_url: string; upload_filename: string; };
type Message = {
    id: string;
    channel_id: string;
    type?: number;
    flags?: number;
    author?: { id: string; };
    attachments?: { id: string; }[];
};

const pending = new Set<string>();
let generation = 0;

function canAddAttachments(msg: Partial<Message>) {
    const me = UserStore.getCurrentUser()?.id;
    return !!me && me === msg.author?.id && (msg.type === 0 || msg.type === 19)
        && !(Number(msg.flags) & (1 << 13)) && (msg.attachments?.length ?? 0) < 10;
}

function currentAttachments(channelId: string, messageId: string, count: number) {
    const msg = MessageStore.getMessage(channelId, messageId) as Message | undefined;
    if (!msg || msg.channel_id !== channelId || msg.id !== messageId || !Array.isArray(msg.attachments)) {
        throw new Error("Message unavailable");
    }

    const remaining = 10 - msg.attachments.length;
    if (count > remaining) {
        showToast?.(remaining <= 0
            ? "You cannot add more attachments to this message."
            : `You can only add ${remaining} more ${remaining === 1 ? "attachment" : "attachments"} to this message.`, "critical");
        return;
    }
    if (!canAddAttachments(msg)) throw new Error("Message no longer editable");
    return msg.attachments;
}

async function addAttachments(channelId: string, messageId: string, files: AttachmentFile[], session: number) {
    if (!files.length || !currentAttachments(channelId, messageId, files.length)) return;
    showToast?.("Uploading, this can take a while...");

    const { body } = await RestAPI.post<{ attachments: UploadSlot[]; }>({
        url: `/channels/${channelId}/attachments`,
        body: {
            files: files.map((file, i) => ({
                filename: file.name,
                file_size: file.bytes.byteLength,
                id: String(i),
                is_clip: false
            }))
        }
    });

    if (session !== generation) return;
    const slots = new Map(body.attachments.map(slot => [String(slot.id), slot]));
    const uploads = files.map((file, i) => {
        const slot = slots.get(String(i));
        if (!slot?.upload_url || !slot.upload_filename) throw new Error("Missing upload slot");
        return { file, slot };
    });
    const added = await Promise.all(uploads.map(async ({ file, slot }) => {
        const result = await fetch(slot.upload_url, { method: "PUT", body: file.bytes });
        if (!result.ok) throw new Error("Upload failed");
        return { id: String(slot.id), uploaded_filename: slot.upload_filename, filename: file.name };
    }));

    // Another edit may have changed the list while the uploads were running.
    if (session !== generation) return;
    const existing = currentAttachments(channelId, messageId, files.length);
    if (!existing) return;
    await RestAPI.patch({
        url: `/channels/${channelId}/messages/${messageId}`,
        body: { attachments: [...existing, ...added] }
    });

    if (session !== generation) return;
    showToast?.(`${files.length === 1 ? "Attachment" : "Attachments"} added successfully!`, "success");
}

async function chooseAttachments(channelId: string, messageId: string, pasted?: AttachmentFile[]) {
    if (pending.has(messageId)) {
        if (pasted) showToast?.("Upload in progress. Paste again when it finishes.", "critical");
        return;
    }
    const session = generation;
    pending.add(messageId);
    try {
        if (pasted && !pasted.length) throw new Error("Could not read clipboard files");
        const files = pasted ?? await pickFiles({ accept: "*/*", multiple: true });
        if (session === generation && files?.length) await addAttachments(channelId, messageId, files, session);
    } catch {
        if (session === generation) showToast?.("Could not add attachments. Check the message and try again.", "critical");
    } finally {
        if (session === generation) pending.delete(messageId);
    }
}

let editable: string[] = [];

definePlugin({
    name: "AddAttachments",
    description: "Allows you to add new attachments while editing messages",
    authors: [Devs.Lumap],
    isVencord: true,

    stop() {
        generation++;
        pending.clear();
        editable = [];
    },

    messagePopoverButton: {
        icon: "icons/Upload.svg",
        render(msg) {
            if (!canAddAttachments(msg)) return null;

            const channel = ChannelStore.getChannel(msg.channel_id);
            if (channel?.type !== 1 && channel?.type !== 3 && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)) return null;

            return {
                label: "Add Attachments",
                icon: "icons/Upload.svg",
                onClick: () => void chooseAttachments(msg.channel_id, msg.id)
            };
        },
    },

    start() {
        editable = [];
        addChatBarButton("AddAttachments", {
            chat: "edit",
            messageIds: editable,
            icon: "icons/Upload.svg",
            tooltip: "Add Attachments",
            onClick({ channelId, messageId }) {
                if (!channelId || !messageId) return;

                const msg = MessageStore.getMessage(channelId, messageId);
                if (msg) void chooseAttachments(channelId, messageId);
            }
        });
    },

    gateway: {
        "equicord:message-edit"({ channelId, messageId }: { channelId: string; messageId: string; }) {
            const msg = MessageStore.getMessage(channelId, messageId);
            editable = editable.filter(id => id !== messageId).slice(-7);
            if (msg && canAddAttachments(msg)) editable.push(messageId);
            updateChatBarButton("AddAttachments", { messageIds: editable });
        },
        "equicord:edit-paste"({ channelId, messageId, files, error }: { channelId: string; messageId: string; files?: { name: string; bytesBase64: string; }[]; error?: string; }) {
            if (!files) {
                showToast?.(error ?? "The files could not be read.", "critical");
                return;
            }

            void chooseAttachments(
                channelId,
                messageId,
                files.map(({ name, bytesBase64 }) => ({ name, bytes: Uint8Array.from(atob(bytesBase64), char => char.charCodeAt(0)) }))
            );
        }
    }
});
