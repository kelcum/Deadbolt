import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const TEXT_MIME_RE = /^(?:text\/|application\/(?:json|xml|javascript|typescript|x-javascript|x-yaml|yaml|toml|x-sh|sql))/i;
const TEXT_EXT_RE = /\.(?:txt|md|markdown|json|jsonc|js|mjs|cjs|ts|mts|cts|jsx|tsx|rs|py|log|csv|tsv|xml|ya?ml|toml|css|scss|less|html?|sh|bash|zsh|bat|cmd|ps1|c|h|cpp|cc|cxx|hpp|cs|java|kt|kts|go|rb|php|sql|ini|cfg|conf|env|diff|patch|vue|svelte|lua|zig|swift|gradle|properties|gitignore|dockerfile|makefile|lock)$/i;
const MAX_COPY_BYTES = 5 * 1024 * 1024;

const copied = new Map<string, number>();
const pending = new Set<string>();
let active = false;

function isTextAttachment(att: any): boolean {
    if (!att?.url && !att?.proxy_url) return false;
    const contentType = String(att.content_type ?? "");
    const filename = String(att.filename ?? "");
    return TEXT_MIME_RE.test(contentType) || TEXT_EXT_RE.test(filename);
}

function resolveAttachmentUrl(att: any): string | undefined {
    const raw = String(att?.url || att?.proxy_url || "").trim();
    if (!raw) return undefined;
    if (raw.startsWith("https://")) return raw;
    if (raw.startsWith("http://")) return `https://${raw.slice(7)}`;
    return undefined;
}

function textAttachments(msg: Record<string, any> | undefined): Record<string, any>[] {
    const files: Record<string, any>[] = Array.isArray(msg?.attachments) ? msg.attachments.filter(isTextAttachment) : [];
    if (Array.isArray(msg?.message_snapshots)) {
        for (const snap of msg.message_snapshots) {
            const attachments = snap?.message?.attachments;
            if (Array.isArray(attachments)) files.push(...attachments.filter(isTextAttachment));
        }
    }
    return files;
}

async function copyAttachment(file: Record<string, any>, messageId?: string) {
    const url = resolveAttachmentUrl(file);
    if (!active || !url || file.size > MAX_COPY_BYTES) return;
    const key = `${messageId}:${file.id}`;
    if (pending.has(key) || copied.has(key)) return;
    pending.add(key);
    try {
        const response = await fetch(url);
        if (!response.ok) throw new Error();
        const bytes = await response.bytes();
        if (!active) return;
        if (bytes.length > MAX_COPY_BYTES) {
            showToast?.("File too large to copy.", "danger");
            return;
        }
        if (!copyToClipboard?.(new TextDecoder().decode(bytes))) throw new Error();
        showToast?.("Copied to clipboard!", "success");
        if (!messageId) return;
        copied.set(key, setTimeout(() => {
            copied.delete(key);
            refreshMessageAccessories(messageId);
        }, 2000));
        refreshMessageAccessories(messageId);
    } catch {
        if (active) showToast?.("Could not copy the file.", "danger");
    } finally {
        pending.delete(key);
    }
}

definePlugin({
    name: "CopyFileContents",
    description: "Adds a button to text file attachments to copy their contents",
    tags: ["Utility"],
    authors: [Devs.Obsidian, Devs.Nuckyz],
    isVencord: true,

    messagePopoverButton: {
        icon: "icons/Copy.svg",
        render(message) {
            const files = textAttachments(message);
            if (message.author && !files.length) return null;
            const tooLarge = files.length > 0 && files.every(file => file.size > MAX_COPY_BYTES);
            const recent = files.length === 1 && copied.has(`${message.id}:${files[0].id}`);
            return {
                label: "Copy File Contents",
                icon: recent ? "icons/CheckmarkSmall.svg" : "icons/Copy.svg",
                tooltipText: recent ? "Copied!" : tooLarge ? "File too large to copy" : "Copy File Contents",
                disabled: tooLarge,
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    if (!active) return;
                    const files = textAttachments(msg);
                    if (files.length === 1) return copyAttachment(files[0], event.messageId);
                    if (!files.length) return;
                    const modal = openModal({
                        title: "Copy File Contents",
                        body: {
                            type: "scroll", maxHeight: 360,
                            children: files.map((file, i) => ({
                                type: "button", id: "copy-" + i, label: file.filename,
                                disabled: file.size > MAX_COPY_BYTES, action: String(i),
                            })),
                        },
                        onAction(action) {
                            const file = files[Number(action)];
                            if (file) void copyAttachment(file, event.messageId);
                            modal.close();
                        },
                    });
                },
            };
        },
    },

    start() {
        active = true;
        addMessageAccessory("CopyFileContents", ({ message, channelId, messageId }) => {
            const files = textAttachments(message);
            if (!files.length) return null;
            return {
                type: "row", wrap: true, gap: 4,
                children: files.map((file, index) => {
                    const recent = copied.has(`${messageId}:${file.id}`);
                    const tooLarge = file.size > MAX_COPY_BYTES;
                    return {
                        type: "button", id: "copy-" + index,
                        icon: recent ? "icons/CheckmarkSmall.svg" : "icons/Copy.svg",
                        tooltip: recent ? "Copied!" : tooLarge ? "File too large to copy" : "Copy File Contents",
                        label: file.filename, size: "small", variant: "secondary",
                        disabled: tooLarge, action: `${channelId}:${messageId}:${file.id}`,
                    };
                }),
            };
        }, undefined, async event => {
            const [channelId, messageId, id] = (event.action ?? "").split(":");
            if (!id) return;
            const msg = await getContextMessage({ channelId, messageId });
            const file = textAttachments(msg).find(item => item.id === id);
            if (file) await copyAttachment(file, messageId);
        });
    },

    stop() {
        active = false;
        removeMessageAccessory("CopyFileContents");
        for (const timer of copied.values()) clearTimeout(timer);
        copied.clear();
        pending.clear();
    },
});
