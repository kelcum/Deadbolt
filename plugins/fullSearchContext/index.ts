const { definePlugin, ui, stores, native, RestAPI } = equicord;

const cleanups: (() => void)[] = [];

async function resolveMessage(channelId: string, messageId: string): Promise<Record<string, any> | undefined> {
    return stores.message(channelId, messageId) ?? await RestAPI.get<Record<string, any>[]>({
        url: `/channels/${channelId}/messages`,
        query: { around: messageId, limit: 1 },
    }).then(response => response.body?.find(message => message.id === messageId)).catch(() => undefined);
}

definePlugin({
    name: "FullSearchContext",
    description: "Makes the message context menu in message search results have all options you'd expect",
    tags: ["Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Syncxv", id: "549244932213309442" },
    ],

    start() {
        cleanups.push(
            ui.contextMenus.add("message", {
                icon: "icons/MagnifyingGlass.svg",
                id: "vc-full-search-context",
                label: "Full Search Actions",
                async onClick(event) {
                    if (!event.channelId || !event.messageId) {
                        native.showToast?.("FullSearchContext: right-click a message to inspect its full context", "info");
                        return;
                    }
                    const ch = stores.channel(event.channelId);
                    const guildId = event.guildId || ch?.guild_id || "@me";
                    const msg = await resolveMessage(event.channelId, event.messageId);
                    const jumpUrl = `https://discord.com/channels/${guildId}/${event.channelId}/${event.messageId}`;
                    native.copyToClipboard?.(jumpUrl);

                    const authorId = msg?.author?.id || event.userId || "";
                    const author = msg?.author?.global_name || msg?.author?.username || authorId || "Unknown";
                    const channelLabel = ch?.name ? `#${ch.name}` : event.channelId;
                    const attachCount = Array.isArray(msg?.attachments) ? msg.attachments.length : 0;
                    const snippet = typeof msg?.content === "string" && msg.content.trim()
                        ? msg.content.slice(0, 300)
                        : "(no text content)";
                    const body = [
                        `Author: ${author}${authorId ? ` (${authorId})` : ""}`,
                        `Channel: ${channelLabel} (${event.channelId})`,
                        `Message ID: ${event.messageId}`,
                        `Attachments: ${attachCount}`,
                        `Jump URL (copied): ${jumpUrl}`,
                        "",
                        snippet,
                    ].join("\n");

                    if (typeof msg?.content === "string" && msg.content.length > 0) {
                        ui.modals.confirm({
                            title: "Full Search Context",
                            body,
                            confirmText: "Copy Message Content",
                            onConfirm() {
                                native.copyToClipboard?.(msg.content);
                                native.showToast?.("FullSearchContext: copied message content", "success");
                            },
                        });
                    } else {
                        ui.modals.alert("Full Search Context", body);
                    }
                },
            }),
            ui.contextMenus.add("message-actions", {
                icon: "icons/Id.svg",
                id: "vc-full-search-copy-author-id",
                label: "Copy Author ID",
                async onClick(event) {
                    const msg = event.channelId && event.messageId
                        ? await resolveMessage(event.channelId, event.messageId)
                        : undefined;
                    const authorId = msg?.author?.id || event.userId;
                    if (!authorId) {
                        native.showToast?.("FullSearchContext: no author ID available", "warning");
                        return;
                    }
                    native.copyToClipboard?.(String(authorId));
                    native.showToast?.(`Copied Author ID: ${authorId}`, "success");
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
