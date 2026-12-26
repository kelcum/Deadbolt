import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { openChannel, openUserProfile, showToast } from "@utils/native";
import definePlugin from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

definePlugin({
    name: "FullSearchContext",
    description: "Makes the message context menu in message search results have all options you'd expect",
    tags: ["Utility"],
    authors: [Devs.Ven, Devs.Aria],
    isVencord: true,
    contextMenus: {
        "message-actions": (children, { channelId, messageId, guildId, userId, isSearchResult }) => {
            if (!isSearchResult || !channelId || !messageId) return;
            const existing = new Set(children.flat().map(item => item?.label?.toLowerCase()));
            const target = { channelId, messageId };
            const rows: Equicord.ContextMenuRow[] = [
                {
                    id: "vc-full-search-jump",
                    label: "Jump to Message",
                    onClick: () => openChannel?.(channelId, guildId ?? null, messageId),
                },
                {
                    id: "vc-full-search-copy-text",
                    label: "Copy Text",
                    async onClick() {
                        const content = (await getContextMessage(target))?.content;
                        if (content) copyToClipboard?.(content);
                        else showToast?.("No message text available.", "warning");
                    },
                },
                {
                    id: "vc-full-search-copy-author-id",
                    label: "Copy Author ID",
                    async onClick() {
                        const author = userId || (await getContextMessage(target))?.author?.id;
                        if (author) copyToClipboard?.(String(author));
                    },
                },
                {
                    id: "vc-full-search-profile",
                    label: "View Profile",
                    async onClick() {
                        const author = userId || (await getContextMessage(target))?.author?.id;
                        if (author) openUserProfile?.(String(author));
                    },
                },
            ];
            const missing = rows.filter(row => !existing.has(row.label?.toLowerCase()));
            if (missing.length) children.push(missing);
        },
    },
});
