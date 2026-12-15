const { definePlugin, ui, native } = equicord;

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
                if (event.userId) native.copyToClipboard?.(`<https://discord.com/users/${event.userId}>`);
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
