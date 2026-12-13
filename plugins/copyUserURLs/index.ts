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
});
