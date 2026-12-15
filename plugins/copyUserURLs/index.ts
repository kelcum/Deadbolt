import { native } from "@api/Native";
import { ui } from "@api/UI";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "CopyUserURLs",
    description: "Adds a 'Copy User URL' option to the user context menu.",
    tags: ["Utility", "Friends"],
    authors: [Devs.castdrian],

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
