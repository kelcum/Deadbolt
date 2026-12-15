import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, RestAPI, ui, messages } = equicord;

const EMBED_SUPPRESSED = 1 << 2;
let removeContextMenu: (() => void) | undefined;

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
            before: "Delete Message",
            requires: "message",
            onClick: async event => {
                const msg = await getContextMessage(event);
                if (!msg) return;
                const flags = typeof msg.flags === "number" ? msg.flags : 0;
                const isSuppressed = (flags & EMBED_SUPPRESSED) !== 0;
                const hasEmbeds = Array.isArray(msg.embeds) && msg.embeds.length > 0;
                const hasSnapshotEmbeds = Array.isArray(msg.message_snapshots)
                    && msg.message_snapshots.some((s: any) => Array.isArray(s?.message?.embeds) && s.message.embeds.length > 0);
                if (!isSuppressed && !hasEmbeds && !hasSnapshotEmbeds) return;
                const nextFlags = isSuppressed ? flags & ~EMBED_SUPPRESSED : flags | EMBED_SUPPRESSED;
                await RestAPI.patch({
                    url: `/channels/${msg.channel_id}/messages/${msg.id}`,
                    body: { flags: nextFlags },
                });
                messages.updateMessage(msg.channel_id, msg.id, { flags: nextFlags });
            },
        });
    },

    stop() {
        removeContextMenu?.();
        removeContextMenu = undefined;
    },
});
