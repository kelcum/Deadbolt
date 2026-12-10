import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

function voiceAttachment(message?: Record<string, any>): Record<string, any> | undefined {
    if (!Array.isArray(message?.attachments)) return;
    const isVoiceMessage = (Number(message.flags) & (1 << 13)) !== 0;
    return message.attachments.find((attachment: Record<string, any>) => {
        const ogg = /^audio\/ogg\b/i.test(attachment?.content_type ?? "")
            || /\.ogg$/i.test(attachment?.filename ?? "");
        const hasVoiceMeta = Boolean(attachment?.waveform || attachment?.duration_secs);
        return ogg || hasVoiceMeta || (isVoiceMessage && String(attachment?.content_type ?? "").startsWith("audio/"));
    });
}

function downloadVoiceUrl(url: string): void {
    if (!url.startsWith("https://")) return;
    native.openExternal?.(url);
    if (native.copyToClipboard?.(url)) {
        native.showToast?.("Opened & copied voice message audio URL", "success");
    } else {
        native.showToast?.("Opened voice message audio URL", "success");
    }
}

let removePopover: (() => void) | null = null;
let removeContextMenu: (() => void) | null = null;

definePlugin({
    name: "VoiceDownload",
    description: "Adds a download to voice messages. (Opens a new browser tab)",
    tags: ["Voice", "Media"],
    authors: [{ name: "puv", id: "469441552251355137" }],

    start() {
        const onDownloadClick = async (event: Equicord.UiClickEvent) => {
            const msg = await getContextMessage(event);
            const att = voiceAttachment(msg);
            if (!att?.url || typeof att.url !== "string") {
                native.showToast?.("VoiceDownload: no voice attachment on message", "info");
                return;
            }
            downloadVoiceUrl(att.url);
        };

        removePopover = ui.messagePopover.add("voice-download", {
            icon: "icons/Download.svg",
            tooltip: "Download voice message",
            label: "Voice DL",
            color: "default",
            onClick: onDownloadClick,
        });

        removeContextMenu = ui.contextMenus.add("message", {
            id: "vc-voice-download",
            label: "Download Voice Message",
            icon: "icons/Download.svg",
            onClick: onDownloadClick,
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
        removeContextMenu?.();
        removeContextMenu = null;
    },

    commands: [
        {
            name: "voicedl",
            description: "Copy/open the download URL for a voice message attachment",
            usage: "/voicedl [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : [...stores.messages(ctx.channelId, 30)].reverse().find(m => Boolean(voiceAttachment(m)));
                const att = voiceAttachment(msg);
                if (!att?.url || typeof att.url !== "string") {
                    if (msgId) {
                        void getContextMessage({ channelId: ctx.channelId, messageId: msgId }).then(fetched => {
                            const fetchedAtt = voiceAttachment(fetched);
                            if (!fetchedAtt?.url || typeof fetchedAtt.url !== "string") {
                                messages.sendBotMessage(ctx.channelId, "VoiceDownload: no voice message found for that message ID.");
                                return;
                            }
                            downloadVoiceUrl(fetchedAtt.url);
                            messages.sendBotMessage(ctx.channelId, `Voice message URL copied: ${fetchedAtt.url}`);
                        });
                        return { cancel: true };
                    }
                    messages.sendBotMessage(ctx.channelId, "VoiceDownload: no voice message found in this channel.");
                    return { cancel: true };
                }
                if (att.url.startsWith("https://")) {
                    native.openExternal?.(att.url);
                }
                native.copyToClipboard?.(att.url);
                messages.sendBotMessage(ctx.channelId, `Voice message URL copied: ${att.url}`);
                return { cancel: true };
            },
        },
    ],
});
