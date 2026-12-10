import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, RestAPI, native, stores, ui, messages } = equicord;

const EMBED_SUPPRESSED = 1 << 2;
const lastMessageInChannel = new Map<string, { id: string; flags: number }>();
let removeContextMenu: (() => void) | undefined;

function resolveMessageFlags(channelId: string, messageId: string): number {
    const cached = stores.message(channelId, messageId);
    if (cached && typeof cached.flags === "number") return cached.flags;
    const last = lastMessageInChannel.get(channelId);
    if (last?.id === messageId) return last.flags;
    return 0;
}

async function patchEmbedSuppression(channelId: string, messageId: string, unsuppress: boolean, currentFlags: number): Promise<void> {
    const nextFlags = unsuppress ? (currentFlags & ~EMBED_SUPPRESSED) : (currentFlags | EMBED_SUPPRESSED);
    try {
        await RestAPI.patch({
            url: `/channels/${channelId}/messages/${messageId}`,
            body: { flags: nextFlags },
        });
        if (lastMessageInChannel.get(channelId)?.id === messageId) {
            lastMessageInChannel.set(channelId, { id: messageId, flags: nextFlags });
        }
        messages.updateMessage(channelId, messageId, { flags: nextFlags });
        native.showToast?.(unsuppress ? "Unsuppressed embeds." : "Suppressed embeds.", "success");
    } catch {
        native.showToast?.("Failed to update message embeds.", "danger");
    }
}

definePlugin({
    name: "UnsuppressEmbeds",
    description: "Allows you to unsuppress embeds in messages",
    authors: [
        { name: "rad", id: "610945092504780823" },
        { name: "HypedDomi", id: "354191516979429376" },
    ],
    tags: ["Chat", "Utility"],

    start() {
        removeContextMenu = ui.contextMenus.add("message", {
            id: "unsuppress-embeds",
            label: "Unsuppress / Suppress Embeds",
            icon: "icons/Eye.svg",
            onClick: async event => {
                const msg = await getContextMessage(event);
                const channelId = String(msg?.channel_id ?? event.channelId ?? "");
                const messageId = String(msg?.id ?? event.messageId ?? "");
                if (!channelId || !messageId) {
                    native.showToast?.("UnsuppressEmbeds: no message selected.", "warning");
                    return;
                }
                const flags = typeof msg?.flags === "number" ? msg.flags : resolveMessageFlags(channelId, messageId);
                const isSuppressed = (flags & EMBED_SUPPRESSED) !== 0;
                const hasEmbeds = Array.isArray(msg?.embeds) && msg.embeds.length > 0;
                const hasSnapshotEmbeds = Array.isArray(msg?.message_snapshots)
                    && msg.message_snapshots.some((s: any) => Array.isArray(s?.message?.embeds) && s.message.embeds.length > 0);
                if (msg && !isSuppressed && !hasEmbeds && !hasSnapshotEmbeds) {
                    native.showToast?.("Message has no embeds to suppress.", "info");
                    return;
                }
                await patchEmbedSuppression(channelId, messageId, isSuppressed, flags);
            },
        });
    },

    stop() {
        removeContextMenu?.();
        removeContextMenu = undefined;
        lastMessageInChannel.clear();
    },

    gateway: {
        MESSAGE_CREATE(msg: { channel_id?: string; id?: string; flags?: number }) {
            if (typeof msg?.channel_id === "string" && typeof msg?.id === "string") {
                lastMessageInChannel.set(msg.channel_id, { id: msg.id, flags: Number(msg.flags) || 0 });
            }
        },
        MESSAGE_UPDATE(msg: { channel_id?: string; id?: string; flags?: number }) {
            if (typeof msg?.channel_id === "string" && typeof msg?.id === "string" && typeof msg.flags === "number") {
                if (lastMessageInChannel.get(msg.channel_id)?.id === msg.id) {
                    lastMessageInChannel.set(msg.channel_id, { id: msg.id, flags: msg.flags });
                }
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        const m = message.content?.trim().match(/^\/(unsuppress|suppress)(?:\s+(\d+))?$/i);
        if (!m) return;
        const unsuppress = m[1].toLowerCase() === "unsuppress";
        const targetId = m[2] ?? lastMessageInChannel.get(channelId)?.id;
        if (!targetId) {
            native.showToast?.("UnsuppressEmbeds: provide a message ID.", "warning");
            return { cancel: true };
        }
        const curFlags = resolveMessageFlags(channelId, targetId);
        void patchEmbedSuppression(channelId, targetId, unsuppress, curFlags);
        return { cancel: true };
    },
});
