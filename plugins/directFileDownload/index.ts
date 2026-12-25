import { saveBytes } from "@api/Files";
import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openExternal } from "@utils/native";
import definePlugin from "@utils/types";

function addDownload(children: Equicord.ContextMenuChildren, context: Equicord.ContextMenuContext) {
    const { channelId, messageId, attachmentId } = context;
    if (!channelId || !messageId) return;
    const message = MessageStore.getMessage(channelId, messageId);
    const files = message?.attachments?.filter((file: Record<string, string>) =>
        (!attachmentId || file.id === attachmentId) && /^https:\/\/(?:cdn\.discordapp\.com|media\.discordapp\.net)\//i.test(file.url)
    ) ?? [];
    if (!files.length) return;

    const rows = files.map((file: Record<string, string>) => ({
        id: `download-file-${file.id}`,
        label: files.length === 1 ? "Download File" : file.filename,
        async onClick() {
            try {
                const response = await fetch(file.url);
                if (!response.ok) throw new Error(String(response.status));
                await saveBytes(file.filename, await response.bytes());
            } catch {
                openExternal?.(file.url);
            }
        },
    }));
    if (rows.length > 1) {
        children.push([{ id: "download-files", label: "Download File", children: rows }]);
        return;
    }
    for (const group of children) {
        if (!Array.isArray(group)) continue;
        const index = group.findIndex(item => item.id === "download" || item.id === `save-attachment-${files[0].id}`);
        if (index < 0) continue;
        group[index] = rows[0];
        return;
    }
    children.push(rows);
}

definePlugin({
    name: "DirectFileDownload",
    description: "Directly download files from Discord instead of opening them in the browser",
    authors: [Devs.imnotplayinginreallife],
    isVencord: true,
    contextMenus: {
        message: addDownload,
        "attachment-context": addDownload,
    },
});
