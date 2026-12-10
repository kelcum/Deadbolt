import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const MAX_ZIP_BYTES = 1024 ** 3;
const MEDIA_EXT_RE = /\.(?:png|jpe?g|gif|webp|avif|bmp|svg|mp4|mov|webm|mkv|mp3|wav|ogg|flac|m4a|opus)$/i;

interface AttachmentEntry {
    filename: string;
    url: string;
    size: number;
}

const settings = definePluginSettings({
    downloadAllFileTypes: {
        type: OptionType.BOOLEAN,
        description: "Also download non-media attachments. Only enable this if you trust what people send you.",
        default: false,
    },
});

function isMediaAttachment(att: Record<string, any>): boolean {
    const ct = typeof att?.content_type === "string" ? att.content_type : "";
    if (ct.startsWith("image/") || ct.startsWith("video/") || ct.startsWith("audio/")) return true;
    const filename = typeof att?.filename === "string" ? att.filename : "";
    return MEDIA_EXT_RE.test(filename);
}

function uniqueFilenames(originals: string[]): string[] {
    const used = new Set<string>();
    return originals.map(original => {
        const dot = original.lastIndexOf(".");
        const base = dot > 0 ? original.slice(0, dot) : original;
        const ext = dot > 0 ? original.slice(dot) : "";
        let name = original;
        for (let i = 1; used.has(name.toLowerCase()); i++) name = `${base}_${i}${ext}`;
        used.add(name.toLowerCase());
        return name;
    });
}

function collectAttachments(msg: Record<string, any>): AttachmentEntry[] {
    const list: any[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
    const eligible = list.filter(att => att && (settings.store.downloadAllFileTypes || isMediaAttachment(att)));
    const names = uniqueFilenames(eligible.map((a, i) => (typeof a.filename === "string" && a.filename) || `attachment_${i + 1}`));
    const results: AttachmentEntry[] = [];
    for (let i = 0; i < eligible.length; i++) {
        const att = eligible[i];
        const url = settings.store.downloadAllFileTypes
            ? (att.url || att.proxy_url)
            : (att.proxy_url || att.url);
        if (typeof url === "string" && url) {
            results.push({
                filename: names[i],
                url,
                size: typeof att.size === "number" && Number.isFinite(att.size) ? att.size : 0,
            });
        }
    }
    return results;
}

function formatBytes(bytes: number): string {
    if (bytes <= 0) return "unknown size";
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
}

let removePopover: (() => void) | null = null;
let active = false;

definePlugin({
    name: "DownloadAllAttachments",
    description: "Adds a popover button to download all attachments in a message at once.",
    tags: ["Utility", "Chat"],
    authors: [
        { name: "dhopcs", id: "206309860038410240" },
        { name: "sprxsheep", id: "130964561900732416" },
    ],
    settings,

    start() {
        active = true;
        removePopover = ui.messagePopover.add("download-all-attachments", {
            icon: "icons/CloudDownload.svg",
            tooltip: "Download All Attachments",
            label: "Download All Attachments",
            async onClick(event) {
                const msg = await getContextMessage(event);
                if (!active) return;
                const entries = msg ? collectAttachments(msg) : [];
                if (!entries.length) {
                    native.showToast?.("No eligible attachments on this message.", "info");
                    return;
                }
                const totalBytes = entries.reduce((sum, a) => sum + a.size, 0);
                if (totalBytes > MAX_ZIP_BYTES) {
                    native.showToast?.("These attachments are too large to zip. Save them one by one instead.", "critical");
                    return;
                }
                const urls = entries.map(e => e.url);
                native.copyToClipboard?.(urls.join("\n"));
                const summary = entries.map(e => `• ${e.filename} (${formatBytes(e.size)})`).join("\n");
                ui.modals.confirm({
                    title: `Download ${entries.length} Attachment${entries.length === 1 ? "" : "s"}`,
                    body: `${summary}\n\nAll ${entries.length} link(s) copied to clipboard. Open them in your browser to download?`,
                    confirmText: "Download All",
                    onConfirm() {
                        for (const url of urls) native.openExternal?.(url);
                        native.showToast?.(`Opened ${entries.length} attachment${entries.length === 1 ? "" : "s"} for download.`, "success");
                    },
                });
            },
        });
    },

    stop() {
        active = false;
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "downloadattachments",
            description: "Collect attachment URLs from a message (or latest message with attachments in this channel)",
            usage: "/downloadattachments [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 50).slice().reverse().find(m => Array.isArray(m?.attachments) && m.attachments.length > 0);
                if (!msg) {
                    messages.sendBotMessage(ctx.channelId, "No message with attachments found.");
                    return { cancel: true };
                }
                const entries = collectAttachments(msg);
                if (entries.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "No eligible attachments found (enable downloadAllFileTypes for non-media files).");
                    return { cancel: true };
                }
                const totalBytes = entries.reduce((sum, a) => sum + a.size, 0);
                if (totalBytes > MAX_ZIP_BYTES) {
                    messages.sendBotMessage(ctx.channelId, "These attachments are too large to zip. Save them one by one instead.");
                    return { cancel: true };
                }
                const urls = entries.map(e => e.url);
                native.copyToClipboard?.(urls.join("\n"));
                messages.sendBotMessage(
                    ctx.channelId,
                    `Copied ${entries.length} attachment ${entries.length === 1 ? "URL" : "URLs"} from message ${msg.id}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
