const { OptionType, definePlugin, definePluginSettings, ui, stores, RestAPI, native, audio, messages } = equicord;

const settings = definePluginSettings({
    noiseSuppression: {
        type: OptionType.BOOLEAN,
        description: "Noise Suppression",
        default: true,
    },
    echoCancellation: {
        type: OptionType.BOOLEAN,
        description: "Echo Cancellation",
        default: true,
    },
});

const AUDIO_URL_RE = /^https?:\/\/\S+\.(ogg|opus|mp3|wav|m4a|webm)(\?\S*)?$/i;
const OGG_OPUS_URL_RE = /^https?:\/\/\S+\.(ogg|opus)(\?\S*)?$/i;

let removeMenu: (() => void) | null = null;
let previewPlayer: ReturnType<typeof audio.createPlayer> | null = null;
let activePreviewModal: Equicord.CustomModalHandle | null = null;

function stopPreview(): void {
    if (!previewPlayer) return;
    try {
        previewPlayer.stop();
        previewPlayer.delete();
    } catch {
        // ignore cleanup errors
    }
    previewPlayer = null;
}

function previewAudioUrl(url: string): void {
    stopPreview();
    if (!url.startsWith("https://")) {
        native.showToast?.("VoiceMessages: only https:// audio URLs can be previewed.", "warning");
        return;
    }
    previewPlayer = audio.createPlayer(url, { volume: 1.0 });
    previewPlayer.play();
    native.showToast?.("VoiceMessages: playing audio preview.", "info");
}

function formatAudioSettings(): string {
    return `Noise Suppression: ${settings.store.noiseSuppression ? "On" : "Off"} | Echo Cancellation: ${settings.store.echoCancellation ? "On" : "Off"}`;
}

function iosFormatWarning(url: string): string {
    if (OGG_OPUS_URL_RE.test(url)) return "";
    return "\n\nNote: Voice Messages must be OggOpus (.ogg/.opus) to be playable on iOS.";
}

function sendAudioLink(channelId: string, url: string, chLabel: string): void {
    void RestAPI.post({
        url: `/channels/${channelId}/messages`,
        body: { content: url },
    })
        .then(() => native.showToast?.(`VoiceMessages: sent audio clip to ${chLabel}.`, "success"))
        .catch(() => native.showToast?.("VoiceMessages: failed to upload voice message.", "danger"));
}

definePlugin({
    name: "VoiceMessages",
    description: "Allows you to send voice messages like on mobile. To do so, right click the upload button and click Send Voice Message",
    tags: ["Voice"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Vap0r1ze", id: "454072114492866560" },
        { name: "Nickyux", id: "427146305651998721" },
    ],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("channel-attach", {
            icon: "icons/Microphone.svg",
            id: "vc-send-vmsg",
            label: "Send Voice Message",
            onClick(event) {
                const ch = event.channelId ? stores.channel(event.channelId) : undefined;
                const chLabel = ch?.name ? `#${ch.name}` : (event.channelId || "current channel");
                const clip = (native.readClipboard?.() || "").trim();
                const isAudioUrl = AUDIO_URL_RE.test(clip);
                const audioSettings = formatAudioSettings();
                if (event.channelId && isAudioUrl) {
                    activePreviewModal?.close();
                    activePreviewModal = null;
                    const channelId = event.channelId;
                    previewAudioUrl(clip);
                    const modal = ui.modals.open({
                        title: `Send Voice Message to ${chLabel}`,
                        size: "md",
                        body: {
                            type: "stack",
                            gap: 8,
                            children: [
                                { type: "text", text: audioSettings, size: 12, color: "muted" },
                                {
                                    type: "text",
                                    text: `Send audio link from clipboard? (Previewing now)\n${clip}${iosFormatWarning(clip)}`,
                                    size: 14,
                                    color: "text",
                                },
                            ],
                        },
                        footer: [
                            { id: "vmsg-cancel", label: "Cancel", variant: "secondary", action: "__eq_close__" },
                            { id: "vmsg-send", label: "Send", variant: "primary", action: "send" },
                        ],
                        onAction(action) {
                            if (action === "send") {
                                stopPreview();
                                sendAudioLink(channelId, clip, chLabel);
                                modal.close();
                            }
                        },
                        onClose() {
                            if (activePreviewModal?.id === modal.id) activePreviewModal = null;
                            stopPreview();
                        },
                    });
                    if (modal.native) {
                        activePreviewModal = modal;
                    } else {
                        stopPreview();
                    }
                    return;
                }
                ui.modals.confirm({
                    title: `Record Voice Message — ${chLabel}`,
                    body: [
                        audioSettings,
                        "",
                        "Native microphone capture & OggOpus attachment upload require native recorder support.",
                        "Tip: copy an audio URL (.ogg/.opus/.mp3/.wav) to your clipboard and click Send Voice Message again, or use /voicemsg <url>.",
                    ].join("\n"),
                    confirmText: settings.store.noiseSuppression ? "Disable Noise Suppression" : "Enable Noise Suppression",
                    onConfirm() {
                        settings.store.noiseSuppression = !settings.store.noiseSuppression;
                        native.showToast?.(
                            `VoiceMessages: noise suppression ${settings.store.noiseSuppression ? "enabled" : "disabled"}.`,
                            "info",
                        );
                    },
                });
            },
        });
    },

    stop() {
        activePreviewModal?.close();
        activePreviewModal = null;
        stopPreview();
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "voicemsg",
            description: "Preview or send an audio URL as a voice message clip",
            usage: "/voicemsg <url | preview <url> | stop | status>",
            execute(ctx) {
                const sub = (ctx.args[0] ?? "").toLowerCase();
                if (!sub || sub === "status") {
                    messages.sendBotMessage(ctx.channelId, `VoiceMessages — ${formatAudioSettings()}`);
                    return { cancel: true };
                }
                if (sub === "stop") {
                    stopPreview();
                    messages.sendBotMessage(ctx.channelId, "VoiceMessages: stopped preview playback.");
                    return { cancel: true };
                }
                if (sub === "preview") {
                    const url = (ctx.args[1] ?? "").trim();
                    if (!AUDIO_URL_RE.test(url)) {
                        messages.sendBotMessage(ctx.channelId, "VoiceMessages: provide a valid audio URL (.ogg/.opus/.mp3/.wav/.m4a/.webm).");
                        return { cancel: true };
                    }
                    previewAudioUrl(url);
                    messages.sendBotMessage(ctx.channelId, `Previewing ${url}${iosFormatWarning(url)}`);
                    return { cancel: true };
                }
                const url = ctx.rawArgs.trim();
                if (!AUDIO_URL_RE.test(url)) {
                    messages.sendBotMessage(ctx.channelId, "VoiceMessages: usage /voicemsg <audioUrl | preview <url> | stop | status>");
                    return { cancel: true };
                }
                const ch = stores.channel(ctx.channelId);
                const chLabel = ch?.name ? `#${ch.name}` : ctx.channelId;
                sendAudioLink(ctx.channelId, url, chLabel);
                return { cancel: true };
            },
        },
    ],
});
