import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const settings = definePluginSettings({
    downloadAllFileTypes: {
        type: OptionType.BOOLEAN,
        description: "Also download non-media attachments. Only enable this if you trust what people send you.",
        default: false,
    },
});

const MAX_ZIP_BYTES = 1024 ** 3;

function downloadAll(message: Record<string, any>) {
    const { id, attachments } = message as { id: string; attachments: Record<string, any>[]; };
    if (attachments.reduce((sum, a) => sum + a.size, 0) > MAX_ZIP_BYTES)
        return showToast?.("These attachments are too large to zip. Save them one by one instead.", "critical");

    const files = attachments.map(file => ({
        name: file.filename,
        urls: settings.store.downloadAllFileTypes ? [file.proxy_url, file.url] : [file.proxy_url],
    }));
    try {
        if (!equicord.native.downloadAttachments)
            return showToast?.("Attachment downloads are unavailable.", "critical");
        if (!equicord.native.downloadAttachments(id, files))
            showToast?.("An attachment download is already in progress.", "critical");
    } catch {
        showToast?.("Could not start attachment download.", "critical");
    }
}

let active = false;

definePlugin({
    name: "DownloadAllAttachments",
    description: "Adds a popover button to download all attachments in a message at once.",
    tags: ["Utility", "Chat"],
    authors: [EquicordDevs.dhopcs, EquicordDevs.ShaunLWM],
    settings,

    messagePopoverButton: {
        icon: "icons/CloudDownload.svg",
        render(message) {
            if (Array.isArray(message.attachments) && !message.attachments.length) return null;
            return {
                label: "Download All Attachments",
                icon: "icons/CloudDownload.svg",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    if (!active || !msg?.attachments?.length) return;
                    downloadAll(msg);
                },
            };
        },
    },

    start() {
        active = true;
    },

    stop() {
        active = false;
    },
});
