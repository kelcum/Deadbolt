const { definePlugin, messages, native, RestAPI, stores, ui } = equicord;

let removeMenu: (() => void) | undefined;

async function resolvePinnedState(channelId: string, messageId: string): Promise<boolean> {
    const cached = stores.message(channelId, messageId);
    if (cached && typeof cached.pinned === "boolean") {
        return cached.pinned;
    }
    try {
        const res = await RestAPI.get<Record<string, any>[]>({
            url: `/channels/${channelId}/messages`,
            query: { around: messageId, limit: 1 },
        });
        const fetched = Array.isArray(res.body) ? res.body.find(m => m?.id === messageId) : undefined;
        if (fetched && typeof fetched.pinned === "boolean") {
            return fetched.pinned;
        }
    } catch {
        // Fall back to unpinned if lookup fails
    }
    return Boolean(cached?.pinned);
}

async function togglePinDirect(channelId: string, messageId: string): Promise<void> {
    const pinned = await resolvePinnedState(channelId, messageId);

    try {
        if (pinned) {
            await RestAPI.del({ url: `/channels/${channelId}/pins/${messageId}` });
            messages.updateMessage(channelId, messageId, { pinned: false });
            native.showToast?.("Message unpinned.", "success");
        } else {
            await RestAPI.put({ url: `/channels/${channelId}/pins/${messageId}` });
            messages.updateMessage(channelId, messageId, { pinned: true });
            native.showToast?.("Message pinned.", "success");
        }
    } catch (err) {
        const reason = err instanceof Error ? err.message : String(err);
        native.showToast?.(`Failed to ${pinned ? "unpin" : "pin"} message: ${reason}`, "danger");
    }
}

definePlugin({
    name: "BypassPinPrompt",
    description: "Bypass the pin prompt when using the pin functions",
    tags: ["Shortcuts"],
    authors: [{ name: "thororen", id: "848339671629299742" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "bypass-pin-prompt-toggle",
            label: "Pin / Unpin (No Prompt)",
            icon: "icons/Pin.svg",
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("Select a message to pin or unpin.", "warning");
                    return;
                }
                void togglePinDirect(event.channelId, event.messageId);
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = undefined;
    },
});
