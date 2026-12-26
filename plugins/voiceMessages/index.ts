import { playAudio } from "@api/AudioPlayer";
import { addContextMenuItem } from "@api/ContextMenu";
import { pickFiles } from "@api/Files";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, PermissionStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { readClipboard } from "@utils/clipboard";
import { Devs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    noiseSuppression: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Noise Suppression",
        default: true,
    },
    echoCancellation: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Echo Cancellation",
        default: true,
    },
});

const AUDIO_URL_RE = /^https?:\/\/\S+\.(ogg|opus|mp3|wav|m4a|webm)(\?\S*)?$/i;
let generation = 0;

let removeMenu: (() => void) | null = null;
let previewPlayer: Equicord.AudioPlayer | null = null;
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
        showToast?.("VoiceMessages: only https:// audio URLs can be previewed.", "warning");
        return;
    }
    previewPlayer = playAudio(url);
    showToast?.("VoiceMessages: playing audio preview.", "info");
}

function sendAudioLink(channelId: string, url: string, chLabel: string): void {
    void RestAPI.post({
        url: `/channels/${channelId}/messages`,
        body: { content: url },
    })
        .then(() => showToast?.(`VoiceMessages: sent audio clip to ${chLabel}.`, "success"))
        .catch(() => showToast?.("VoiceMessages: failed to upload voice message.", "danger"));
}

definePlugin({
    name: "VoiceMessages",
    description: "Send an Ogg Opus file as a voice message from the attachment menu.",
    tags: ["Voice"],
    authors: [Devs.Ven, Devs.Vap, Devs.Nickyux],
    isVencord: true,
    isModified: true,
    settings,

    start() {
        removeMenu = addContextMenuItem("channel-attach", {
            icon: "icons/Microphone.svg",
            id: "vc-send-vmsg",
            label: "Send Voice Message",
            render({ channelId }) {
                const ch = channelId ? ChannelStore.getChannel(channelId) : undefined;
                return ch?.guild_id && !(PermissionStore.can(PermissionsBits.SEND_VOICE_MESSAGES, ch) && PermissionStore.can(PermissionsBits.SEND_MESSAGES, ch)) ? null : {};
            },
            onClick(event) {
                const ch = event.channelId ? ChannelStore.getChannel(event.channelId) : undefined;
                if (ch?.guild_id && !(PermissionStore.can(PermissionsBits.SEND_VOICE_MESSAGES, ch) && PermissionStore.can(PermissionsBits.SEND_MESSAGES, ch))) return;
                const chLabel = ch?.name ? `#${ch.name}` : (event.channelId || "current channel");
                const clip = (readClipboard?.() || "").trim();
                const isAudioUrl = AUDIO_URL_RE.test(clip);
                const channelId = event.channelId;
                const userId = UserStore.getCurrentUser()?.id;
                if (!channelId || !userId) return;
                activePreviewModal?.close();
                activePreviewModal = null;
                const token = ++generation;
                const current = () => generation === token && SelectedChannelStore.getChannelId() === channelId
                    && UserStore.getCurrentUser()?.id === userId;
                let picked: { bytes: Uint8Array; duration: number; } | undefined;
                let busy = false;
                const modal = openModal({
                    title: "Voice Message - " + chLabel,
                    size: "sm",
                    body: { type: "text", text: isAudioUrl ? "Clipboard link: " + clip : "Choose an Ogg Opus recording." },
                    footer: [
                        ...(isAudioUrl ? [{ label: "Preview Link", action: "preview" }, { label: "Send Link", action: "link" }] : []),
                        { label: "Choose File", action: "choose" },
                    ],
                    async onAction(action) {
                        if (!current() || busy) return;
                        if (!picked && isAudioUrl && action === "preview") return previewAudioUrl(clip);
                        if (!picked && isAudioUrl && action === "link") {
                            sendAudioLink(channelId, clip, chLabel);
                            modal.close();
                            return;
                        }
                        if (action === "choose") {
                            stopPreview();
                            busy = true;
                            try {
                                const file = (await pickFiles({ accept: ".ogg,.opus" }))?.[0];
                                if (!file || !current()) return;
                                const { bytes, name } = file;
                                const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
                                const decoder = new TextDecoder();
                                let skip = 0;
                                let serial = 0;
                                let samples = 0;
                                for (let offset = 0; offset < bytes.length;) {
                                    if (decoder.decode(bytes.subarray(offset, offset + 4)) !== "OggS" || bytes[offset + 4] !== 0) throw new Error();
                                    const segments = view.getUint8(offset + 26);
                                    const body = offset + 27 + segments;
                                    let end = body;
                                    for (let i = offset + 27; i < body; i++) end += view.getUint8(i);
                                    if (end > bytes.length) throw new Error();
                                    if (offset === 0) {
                                        if (end - body < 19 || decoder.decode(bytes.subarray(body, body + 8)) !== "OpusHead") throw new Error();
                                        skip = view.getUint16(body + 10, true);
                                        serial = view.getUint32(offset + 14, true);
                                    }
                                    if (view.getUint32(offset + 14, true) !== serial) throw new Error();
                                    if (end === bytes.length && (bytes[offset + 5] & 4)) {
                                        samples = Number(view.getBigUint64(offset + 6, true)) - skip;
                                    }
                                    offset = end;
                                }
                                if (!Number.isSafeInteger(samples) || samples <= 0) throw new Error();
                                const duration = samples / 48000;
                                picked = { bytes, duration };
                                modal.update({
                                    body: { type: "text", text: name + " (" + duration.toFixed(1) + " s)" },
                                    footer: [{ label: "Choose File", action: "choose" }, { label: "Send", variant: "primary", action: "send" }],
                                });
                            } catch {
                                if (current()) showToast?.("Choose a complete Ogg Opus file up to 32 MiB.", "danger");
                            } finally {
                                busy = false;
                            }
                            return;
                        }
                        if (action !== "send" || !picked) return;
                        const channel = ChannelStore.getChannel(channelId);
                        if (!channel || (channel.guild_id && !(PermissionStore.can(PermissionsBits.SEND_VOICE_MESSAGES, channel) && PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel)))) return;
                        const { bytes, duration } = picked;
                        const filename = "voice-message.ogg";
                        const path = "/channels/" + channelId;
                        busy = true;
                        modal.update({ footer: [{ label: "Uploading", action, disabled: true }] });
                        try {
                            const reservation = await RestAPI.post({
                                url: path + "/attachments",
                                body: { files: [{ id: "0", filename, file_size: bytes.length, original_content_type: "audio/ogg" }] },
                            });
                            if (!current()) return;
                            const slot = reservation.body?.attachments?.[0];
                            if (!reservation.ok || !slot?.upload_url || !slot.upload_filename) throw new Error();
                            const uploaded = await fetch(slot.upload_url, { method: "PUT", body: bytes });
                            if (!current()) return;
                            if (!uploaded.ok) throw new Error();
                            const sent = await RestAPI.post({
                                url: path + "/messages",
                                body: {
                                    flags: 1 << 13, content: "",
                                    attachments: [{ id: "0", filename, uploaded_filename: slot.upload_filename, duration_secs: duration, waveform: "AAAAAAAAAAAA" }],
                                },
                            });
                            if (!sent.ok) throw new Error();
                            if (current()) modal.close();
                        } catch {
                            if (current()) showToast?.("Could not send the voice message.", "danger");
                        } finally {
                            busy = false;
                            if (current()) modal.update({ footer: [{ label: "Send", variant: "primary", action: "send" }] });
                        }
                    },
                    onClose() {
                        if (token !== generation) return;
                        generation++;
                        activePreviewModal = null;
                        stopPreview();
                    },
                });
                if (modal.native) activePreviewModal = modal;
            },
        });
    },

    stop() {
        generation++;
        activePreviewModal?.close();
        activePreviewModal = null;
        stopPreview();
        removeMenu?.();
        removeMenu = null;
    },
});
