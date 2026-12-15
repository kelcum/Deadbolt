const { definePlugin, ui, native } = equicord;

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
            requires: "user",
            onClick(event) {
                if (event.userId) native.copyToClipboard?.(`<@${event.userId}>`);
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
