const { definePlugin, ui, stores, messages, native } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "CopyUserMention",
    description: "Adds a button to copy user's mention on the user context menu, works best with ValidUser.",
    tags: ["Chat", "Utility"],
    authors: [
        { name: "Cortex", id: "913205935319691335" },
        { name: "castdrian", id: "224617799434108928" },
    ],

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            icon: "icons/At.svg",
            id: "vc-copy-user-mention",
            label: "Copy User Mention",
            onClick(event) {
                const id = event.userId;
                if (!id) {
                    native.showToast?.("CopyUserMention: no user selected", "warning");
                    return;
                }
                const mention = `<@${id}>`;
                if (native.copyToClipboard?.(mention)) {
                    native.showToast?.(`Copied mention ${mention}`, "success");
                }
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "copymention",
            description: "Copy a user's Discord mention (<@id>) to clipboard",
            usage: "/copymention [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!id) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /copymention <userId>");
                    return { cancel: true };
                }
                const mention = `<@${id}>`;
                native.copyToClipboard?.(mention);
                messages.sendBotMessage(ctx.channelId, `Copied mention: ${mention}`);
                return { cancel: true };
            },
        },
    ],
});
