import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { copyToClipboard } from "@utils/clipboard";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const UserContextMenuPatch: NavContextMenuPatchCallback = (children, { userId }) => {
    if (!userId) return;
    children.push({
        id: "vc-copy-user-mention",
        label: "Copy User Mention",
        onClick: () => copyToClipboard?.(`<@${userId}>`),
    });
};

definePlugin({
    name: "CopyUserMention",
    description: "Adds a button to copy user's mention on the user context menu, works best with ValidUser.",
    tags: ["Chat", "Utility"],
    authors: [EquicordDevs.Cortex, Devs.castdrian],

    contextMenus: {
        "user-context": UserContextMenuPatch,
    },
});
