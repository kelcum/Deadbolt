const { definePlugin, native, ui } = equicord;

const DOUBLE_PICK_WINDOW_MS = 10_000;
const stagedByChannel = new Map<string, { stickerIds: string[]; stagedAt: number }>();
let removeButton: (() => void) | null = null;

function syncChatButton(): void {
    const count = stagedByChannel.size;
    if (count > 0 && !removeButton) {
        removeButton = ui.chatButtons.add("sticker-paste", {
            icon: "icons/Sticker.svg",
            active: true,
            color: "brand",
            tooltip: "Staged sticker ready — send a message to attach it, or click to clear",
            onClick(ev) {
                if (ev.channelId && stagedByChannel.has(ev.channelId)) {
                    stagedByChannel.delete(ev.channelId);
                } else {
                    stagedByChannel.clear();
                }
                syncChatButton();
                native.showToast?.("Cleared staged sticker.", "info");
            },
        });
    } else if (count === 0 && removeButton) {
        removeButton();
        removeButton = null;
    }
}

definePlugin({
    name: "StickerPaste",
    description: "Makes picking a sticker in the sticker picker insert it into the chatbox instead of instantly sending",
    tags: ["Emotes", "Chat"],
    authors: [{ name: "Im_Banana", id: "635250116688871425" }],

    stop() {
        stagedByChannel.clear();
        removeButton?.();
        removeButton = null;
    },

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        const match = /^\/channels\/(\d+)\/messages(?:\?|$)/.exec(req.url);
        if (!match) return;
        const channelId = match[1];

        const stickerIds: string[] = Array.isArray(req.body.sticker_ids)
            ? req.body.sticker_ids.map((id: unknown) => String(id)).filter(Boolean)
            : [];
        const content = typeof req.body.content === "string" ? req.body.content.trim() : "";

        // Intercept bare sticker-only sends and stage them for the next message (or send on repeat pick).
        if (stickerIds.length > 0 && !content) {
            const existing = stagedByChannel.get(channelId);
            const sameSticker = existing
                && existing.stickerIds.length === stickerIds.length
                && existing.stickerIds.every((id, i) => id === stickerIds[i]);
            if (sameSticker && Date.now() - existing.stagedAt <= DOUBLE_PICK_WINDOW_MS) {
                stagedByChannel.delete(channelId);
                syncChatButton();
                return;
            }
            stagedByChannel.set(channelId, { stickerIds, stagedAt: Date.now() });
            syncChatButton();
            native.showToast?.(
                "Sticker staged — send a message to include it, or pick it again to send immediately.",
                "info",
            );
            return { cancel: true };
        }

        // Attach any staged sticker to the next outgoing message in the same channel.
        const staged = stagedByChannel.get(channelId);
        if (staged && stickerIds.length === 0) {
            req.body.sticker_ids = staged.stickerIds;
            stagedByChannel.delete(channelId);
            syncChatButton();
        }
    },
});
