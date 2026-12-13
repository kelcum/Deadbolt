import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, RestAPI, native, ui, messages } = equicord;

const EMBED_SUPPRESSED = 1 << 2;
let removeContextMenu: (() => void) | undefined;

async function patchEmbedSuppression(channelId: string, messageId: string, unsuppress: boolean, currentFlags: number): Promise<void> {
    const nextFlags = unsuppress ? (currentFlags & ~EMBED_SUPPRESSED) : (currentFlags | EMBED_SUPPRESSED);
    try {
        await RestAPI.patch({
            url: `/channels/${channelId}/messages/${messageId}`,
            body: { flags: nextFlags },
        });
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
                const flags = typeof msg?.flags === "number" ? msg.flags : 0;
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
    },
});
