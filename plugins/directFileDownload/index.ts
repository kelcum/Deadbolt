const { definePlugin, ui, stores, native, RestAPI } = equicord;

const ALLOWED_HOSTS = new Set(["cdn.discordapp.com", "media.discordapp.net"]);

let removeContextMenu: (() => void) | null = null;
let active = false;

function isAllowedAttachmentUrl(rawUrl: string): boolean {
    try {
        const parsed = new URL(rawUrl);
        return parsed.protocol === "https:" && ALLOWED_HOSTS.has(parsed.hostname);
    } catch {
        return false;
    }
}

function saveAttachment(downloadURL: string, filename?: string): boolean {
    if (!isAllowedAttachmentUrl(downloadURL)) {
        native.showToast?.("DirectFileDownload: blocked non-Discord attachment URL.", "warning");
        return false;
    }
    try {
        if (native.downloadToDownloads?.(downloadURL, filename)) return true;
    } catch {
        // Fall back to opening externally if direct download is unavailable.
    }
    native.openExternal?.(downloadURL);
    return true;
}

definePlugin({
    name: "DirectFileDownload",
    description: "Directly download files from Discord instead of opening them in the browser",
    authors: [{ name: "I'm not playing in real life", id: "841939724306087986" }],

    start() {
        active = true;
        removeContextMenu = ui.contextMenus.add("message", {
            id: "direct-file-download",
            label: "Direct Download Attachments",
            icon: "icons/Download.svg",
            async onClick(event) {
                if (!event.channelId || !event.messageId) return;
                let msg = stores.message(event.channelId, event.messageId);
                if (!msg) {
                    try {
                        const res = await RestAPI.get<any[]>({
                            url: `/channels/${encodeURIComponent(event.channelId)}/messages`,
                            query: { around: event.messageId, limit: 1 },
                        });
                        if (!active) return;
                        if (Array.isArray(res.body)) {
                            msg = res.body.find((m: any) => String(m?.id) === String(event.messageId));
                        }
                    } catch {
                        // Fall through
                    }
                }
                const attachments = Array.isArray(msg?.attachments) ? msg.attachments : [];
                const items = attachments
                    .map((a: any) => ({
                        url: typeof a?.url === "string" && a.url ? a.url : (typeof a?.proxy_url === "string" ? a.proxy_url : ""),
                        filename: typeof a?.filename === "string" ? a.filename : undefined,
                    }))
                    .filter((item: { url: string; filename?: string }) => item.url && isAllowedAttachmentUrl(item.url));
                if (!items.length) {
                    native.showToast?.("No Discord attachments found on this message.", "info");
                    return;
                }
                for (const item of items) saveAttachment(item.url, item.filename);
                native.showToast?.(
                    `Saving ${items.length} attachment${items.length === 1 ? "" : "s"} to Downloads...`,
                    "success",
                );
            },
        });
    },

    stop() {
        active = false;
        removeContextMenu?.();
        removeContextMenu = null;
    },
});
