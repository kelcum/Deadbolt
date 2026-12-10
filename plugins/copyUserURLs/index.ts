const { definePlugin, ui, stores, messages, native } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "CopyUserURLs",
    description: "Adds a 'Copy User URL' option to the user context menu.",
    tags: ["Utility", "Friends"],
    authors: [{ name: "castdrian", id: "224617799434108928" }],

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            icon: "icons/Link.svg",
            id: "vc-copy-user-url",
            label: "Copy User URL",
            onClick(event) {
                const id = event.userId;
                if (!id) {
                    native.showToast?.("CopyUserURLs: no user selected", "warning");
                    return;
                }
                const url = `<https://discord.com/users/${id}>`;
                if (native.copyToClipboard?.(url)) {
                    native.showToast?.(`Copied ${url}`, "success");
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
            name: "copyuserurl",
            description: "Copy a user's Discord profile URL (<https://discord.com/users/ID>)",
            usage: "/copyuserurl [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!id) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /copyuserurl <userId>");
                    return { cancel: true };
                }
                const url = `<https://discord.com/users/${id}>`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Copied user URL: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
