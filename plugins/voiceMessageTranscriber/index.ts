import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { MessageStore } from "@api/Stores";
import { definePluginSettings } from "@api/Settings";
import * as Storage from "@api/Storage";
import { copyToClipboard } from "@utils/clipboard";
import { Devs, EquicordDevs } from "@utils/constants";
import { confirmAction, showAlert } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const CACHE_KEY = "whisperCache";
const IS_VOICE_MESSAGE = 1 << 13;

const LEGACY_MODELS: Record<string, string> = {
    "Xenova/whisper-tiny": "onnx-community/whisper-tiny",
    "Xenova/whisper-base": "onnx-community/whisper-base",
    "Xenova/whisper-small": "onnx-community/whisper-small",
    "Xenova/whisper-medium": "onnx-community/whisper-large-v3-turbo",
};

const MODEL_SIZES: Record<string, { quantized: string; full: string; gpu: string }> = {
    "onnx-community/whisper-tiny": { quantized: "~40 MB", full: "~150 MB", gpu: "~75 MB" },
    "onnx-community/whisper-base": { quantized: "~77 MB", full: "~290 MB", gpu: "~145 MB" },
    "onnx-community/whisper-small": { quantized: "~250 MB", full: "~970 MB", gpu: "~490 MB" },
    "onnx-community/whisper-large-v3-turbo": { quantized: "~1.1 GB", full: "~3.2 GB", gpu: "~1.6 GB" },
};

let running = false;

function getCache(): Record<string, string> {
    const raw = Storage.get<unknown>(CACHE_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, string>) : {};
}

function getCacheByteSize(cache: Record<string, string>): number {
    let bytes = 0;
    for (const [k, v] of Object.entries(cache)) {
        bytes += k.length + v.length;
    }
    return bytes;
}

function formatSize(bytes: number): string {
    if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
    if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${bytes} B`;
}

function findVoiceAttachment(msg?: Record<string, any>): Record<string, any> | undefined {
    if (!msg || !Array.isArray(msg.attachments)) return undefined;
    const isVoice = (Number(msg.flags ?? 0) & IS_VOICE_MESSAGE) !== 0;
    return msg.attachments.find((att: Record<string, any>) => {
        const ogg = /^audio\/ogg\b/i.test(att?.content_type ?? "") || /\.ogg$/i.test(att?.filename ?? "");
        return ogg || Boolean(att?.waveform) || (isVoice && String(att?.content_type ?? "").startsWith("audio/"));
    });
}

function transcript(message: Record<string, any>, attachment: Record<string, any>) {
    const cache = getCache();
    const text = cache[message.id] || cache[attachment.url];
    return typeof text === "string" && text.trim() ? text : undefined;
}

function currentModelSummary(): string {
    const model = String(settings.store.selectedModel || "onnx-community/whisper-base");
    const sizes = MODEL_SIZES[model];
    const mode = settings.store.useGpu ? "gpu" : settings.store.quantized ? "quantized" : "full";
    const size = sizes ? sizes[mode] : "";
    return `${model} (${settings.store.useGpu ? "GPU" : settings.store.quantized ? "CPU Quantized" : "CPU Full"}${size ? `, ${size}` : ""})`;
}

const settings = definePluginSettings({
    embed: {
        onChange: () => refreshMessageAccessories(),
        type: OptionType.BOOLEAN,
        description: "Display transcription directly in the voice message attachment instead of a modal.",
        default: false,
        restartNeeded: false,
    },
    maintainHorizontal: {
        onChange: () => refreshMessageAccessories(),
        type: OptionType.BOOLEAN,
        description: "Maintain horizontal size for the embedded transcription box and expand vertically.",
        default: false,
        restartNeeded: false,
    },
    selectedModel: {
        type: OptionType.SELECT,
        description: "Model size.",
        options: [
            { label: "Tiny (Fastest, lowest accuracy)", value: "onnx-community/whisper-tiny" },
            { label: "Base (Recommended)", value: "onnx-community/whisper-base", default: true },
            { label: "Small", value: "onnx-community/whisper-small" },
            { label: "Large v3 Turbo (Best accuracy, GPU recommended)", value: "onnx-community/whisper-large-v3-turbo" },
        ],
        restartNeeded: false,
    },
    useGpu: {
        type: OptionType.BOOLEAN,
        description: "Run the model on your GPU (WebGPU) when supported. Much faster, and makes the larger models usable. Falls back to CPU if unavailable.",
        default: true,
        restartNeeded: false,
    },
    quantized: {
        type: OptionType.BOOLEAN,
        description: "Use quantized models when running on CPU (smaller size, slight quality loss).",
        default: true,
        restartNeeded: false,
    },
    deleteModalFiles: {
        type: OptionType.COMPONENT,
        description: "Delete cached files from storage.",
        render(): Equicord.UiNode {
            const cache = getCache();
            const count = Object.keys(cache).length;
            const sizeLabel = formatSize(getCacheByteSize(cache));
            return {
                type: "row",
                gap: 8,
                justify: "between",
                children: [
                    {
                        type: "text",
                        text: count > 0
                            ? `${count} cached transcription(s) stored locally (${sizeLabel})`
                            : "No cached transcriptions stored locally",
                        color: "muted",
                    },
                    {
                        type: "button",
                        id: "vmt-clear-cache",
                        label: `Delete all cached files (${sizeLabel})`,
                        icon: "icons/Trash.svg",
                        variant: "danger",
                        disabled: count === 0,
                        action: "clear",
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "clear") {
                Storage.set(CACHE_KEY, {});
                refreshMessageAccessories();
                showToast?.("Cleared cached Whisper transcription files.", "success");
            }
        },
    },
});

async function handleTranscribeClick(event: Equicord.UiClickEvent): Promise<void> {
    const msg = await getContextMessage(event);
    if (!running) return;
    const att = findVoiceAttachment(msg);
    if (!msg || !att) {
        showToast?.("VoiceMessageTranscriber: no voice message attachment on this message.", "info");
        return;
    }
    const cached = transcript(msg, att);
    if (cached) {
        if (settings.store.embed && msg?.id) {
            refreshMessageAccessories(String(msg.id));
            showToast?.("Displayed embedded voice transcription.", "info");
            return;
        }
        confirmAction({
            title: "Voice Message Transcription",
            body: cached,
            confirmText: "Copy Text",
            onConfirm() {
                if (copyToClipboard?.(cached)) {
                    showToast?.("Copied transcription to clipboard.", "success");
                }
            },
        });
        return;
    }
    showAlert(
        "Voice Message Transcriber",
        [
            `Configured Whisper model: ${currentModelSummary()}`,
            `Display mode: ${settings.store.embed ? "Embedded" : "Modal"}${settings.store.maintainHorizontal ? " (fixed width)" : ""}`,
            "",
            "On-device Whisper ONNX/WebGPU inference requires a native Rust Whisper/ONNX runtime hook in Phoenix.",
        ].join("\n"),
    );
}

definePlugin({
    name: "VoiceMessageTranscriber",
    description: "Displays locally cached voice message transcriptions.",
    tags: ["Chat", "Media", "Utility", "Voice"],
    authors: [Devs.TheSun, EquicordDevs.tt],
    settings,

    start() {
        running = true;
        const migrated = LEGACY_MODELS[String(settings.store.selectedModel)];
        if (migrated) {
            settings.store.selectedModel = migrated as typeof settings.store.selectedModel;
        }

        addMessageAccessory("VoiceMessageTranscriber", ({ message }) => {
            if (!settings.store.embed) return null;
            const att = findVoiceAttachment(message);
            if (!att) return null;
            const text = transcript(message, att);
            if (!text) return null;
            return {
                type: "stack", gap: 4, width: settings.store.maintainHorizontal ? 300 : undefined,
                children: [
                    { type: "text", text, size: 13 },
                    { type: "button", id: "copy", label: "Copy Transcript", action: "copy", size: "small" },
                ],
            };
        }, undefined, ({ channelId, messageId, action }) => {
            if (action !== "copy" || !channelId || !messageId) return;
            const message = MessageStore.getMessage(channelId, messageId);
            const att = findVoiceAttachment(message);
            if (!message || !att) return;
            const text = transcript(message, att);
            if (text && copyToClipboard?.(text)) showToast?.("Copied transcription to clipboard.", "success");
        });
    },

    messagePopoverButton: {
        icon: "icons/Transcript.svg",
        render(message) {
            if (!findVoiceAttachment(message)) return null;
            return { icon: "icons/Transcript.svg", label: "Voice Transcript", onClick: handleTranscribeClick };
        },
    },

    stop() {
        running = false;
        removeMessageAccessory("VoiceMessageTranscriber");
    },
});
