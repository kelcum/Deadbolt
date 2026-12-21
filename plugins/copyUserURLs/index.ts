import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const UserContextMenuPatch: NavContextMenuPatchCallback = (children, { userId }) => {
    if (!userId) return;
    children.push({
        id: "vc-copy-user-url",
        label: "Copy User URL",
        onClick: () => copyToClipboard?.(`<https://discord.com/users/${userId}>`),
    });
};

definePlugin({
    name: "CopyUserURLs",
    description: "Adds a 'Copy User URL' option to the user context menu.",
    tags: ["Utility", "Friends"],
    authors: [Devs.castdrian],
    isVencord: true,

    contextMenus: {
        "user-context": UserContextMenuPatch,
    },
});
