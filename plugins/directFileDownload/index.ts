import { saveBytes } from "@api/Files";
import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openExternal } from "@utils/native";
import definePlugin from "@utils/types";

function addDownload(children: Equicord.ContextMenuChildren, context: Equicord.ContextMenuContext) {
    const { channelId, messageId, attachmentId } = context;
    if (!channelId || !messageId) return;
    const message = MessageStore.getMessage(channelId, messageId);
    const files: Record<string, string>[] = message?.attachments?.filter((file: Record<string, string>) =>
        (!attachmentId || file.id === attachmentId) && /^https:\/\/(?:cdn\.discordapp\.com|media\.discordapp\.net)\//i.test(file.url)
    ) ?? [];
    if (!files.length) return;

    const rows = files.map(file => ({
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
    const pending = new Map(files.map((file, i) => [`save-attachment-${file.id}`, rows[i]]));
    for (const group of children) {
        if (!Array.isArray(group)) continue;
        for (const [index, item] of group.entries()) {
            const target = item.id === "download" && rows.length === 1 ? `save-attachment-${files[0].id}` : item.id;
            if (!target) continue;
            const row = pending.get(target);
            if (!row) continue;
            group[index] = { ...row, label: item.label || row.label };
            pending.delete(target);
        }
    }
    if (!pending.size) return;
    const remaining = [...pending.values()];
    if (rows.length > 1) {
        children.push([{ id: "download-files", label: "Download File", children: remaining }]);
    } else {
        children.push(remaining);
    }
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
