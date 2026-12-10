const { definePlugin, ui, native, stores, messages } = equicord;

let removeBtn: (() => void) | undefined;

function preview(text?: string, channelId?: string) {
    const content = text?.trim();
    if (!content) {
        ui.modals.alert("Message Preview", "Copy draft text to your clipboard or run /preview <message> to preview it.");
        return;
    }
    const me = stores.me();
    const authorName = me?.global_name || me?.username || "You";
    const ch = channelId ? stores.channel(channelId) : undefined;
    const channelLabel = ch?.name ? ` in #${ch.name}` : "";
    const title = `Message Preview — ${authorName}${channelLabel}`;
    if (channelId) {
        messages.sendBotMessage(channelId, { title, content });
    }
    ui.modals.alert(title, `${content}\n\n(${content.length} chars)`);
}

definePlugin({
    name: "PreviewMessage",
    description: "Lets you preview your message before sending it.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Syncxv", id: "549244932213309442" }],

    start() {
        removeBtn = ui.chatButtons.add("preview-message", {
            icon: "icons/Eye.svg",
            tooltip: "Preview Message",
            color: "default",
            onClick: event => preview(native.readClipboard?.(), event.channelId),
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = undefined;
    },

    commands: [{
        name: "preview",
        description: "Preview text locally without sending it",
        usage: "/preview <message>",
        execute(ctx) {
            preview(ctx.rawArgs, ctx.channelId);
            return { cancel: true };
        },
    }],
});
