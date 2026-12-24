import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { MessageStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

import { getContextMessage } from "../viewRaw/messageContext";

const MAX_BYTES = 16 * 1024 * 1024;
const PAGE_LINES = 200;
const MAX_LINE_CHARS = 1000;
const CONTEXT_LINES = 3;
const extensions = /\.(?:txt|text|log|lua|luau|js|mjs|cjs|jsx|ts|tsx|json|jsonc|jsonl|ndjson|py|pyw|rb|rs|go|java|kt|kts|c|h|cc|cpp|hpp|cs|swift|sh|bash|zsh|fish|ps1|bat|cmd|md|markdown|rst|html?|css|scss|sass|less|xml|svg|ya?ml|toml|ini|cfg|conf|properties|csv|tsv|sql|graphql|gql|php|pl|r|asm|s|diff|patch|tex|v|sv|vb|vue|svelte|rbxlx|rbxmx|env|gitignore|gitattributes|dockerfile)$/i;

type Attachment = Record<string, any>;

const settings = definePluginSettings({
    showButton: {
        type: OptionType.BOOLEAN,
        description: "Show a full preview button below text attachments.",
        default: true,
    },
});

const isTextFile = ({ filename, content_type = "" }: Attachment) =>
    extensions.test(filename) || /^(?:dockerfile|makefile|license|readme|\.gitignore|\.env)$/i.test(filename) || /^text\//i.test(content_type);

function isAttachmentUrl(value: string) {
    const { protocol, hostname, pathname } = new URL(value);
    return protocol === "https:" && /^(?:cdn\.discordapp\.com|media\.discordapp\.net)$/.test(hostname) && /^\/attachments\/\d+\/\d+\/[^/]+$/.test(pathname);
}

const previewable = (message?: Record<string, any>): Attachment[] => message?.attachments?.filter((a: Attachment) => isTextFile(a) && isAttachmentUrl(a.url)) ?? [];

const nameOf = ({ filename }: Attachment) => filename.startsWith("SPOILER_") ? "Spoiler file" : filename;

const CP1252 = "€\x81‚ƒ„…†‡ˆ‰Š‹Œ\x8dŽ\x8f\x90‘’“”•–—˜™š›œ\x9džŸ";

function decode(bytes: Uint8Array): { text: string; encoding: string; } {
    const littleEndian = bytes[0] === 0xff && bytes[1] === 0xfe;
    if (!littleEndian && !(bytes[0] === 0xfe && bytes[1] === 0xff)) {
        try {
            return { text: new TextDecoder("utf-8", { fatal: true }).decode(bytes), encoding: "UTF-8" };
        } catch {
            const parts: string[] = [];
            for (let at = 0; at < bytes.length; at += 8192) parts.push(String.fromCharCode(...bytes.subarray(at, at + 8192)));
            return { text: parts.join("").replace(/[\x80-\x9f]/g, c => CP1252[c.charCodeAt(0) - 0x80]), encoding: "Windows-1252" };
        }
    }
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const parts: string[] = [];
    for (let at = 2; at + 1 < bytes.length; at += 8192) {
        const codes: number[] = [];
        for (let i = at; i < Math.min(at + 8192, bytes.length - 1); i += 2) codes.push(view.getUint16(i, littleEndian));
        parts.push(String.fromCharCode(...codes));
    }
    return { text: parts.join(""), encoding: littleEndian ? "UTF-16LE" : "UTF-16BE" };
}

async function loadText({ url, size }: Attachment) {
    if (size > MAX_BYTES) throw new Error("This file is over the 16 MB preview limit.");
    const response = await fetch(url);
    if (!response.ok) throw new Error(`Couldn't open this file (HTTP ${response.status}). Its link may have expired.`);
    const { text, encoding } = decode(await response.bytes());
    if (text.includes("\0")) throw new Error("This file looks like binary data, not text.");
    return { text: text.replace(/\r\n?/g, "\n"), encoding };
}

function openPreview(attachment: Attachment) {
    const userId = UserStore.getCurrentUser()?.id;
    let text = "";
    let encoding = "";
    let failed = false;
    let font = 13;
    let lines: string[] | undefined;
    let first = 0;
    let target = -1;
    let query = "";
    let line = "";
    let status = "";

    const page = () => lines?.slice(first, first + PAGE_LINES) ?? [];
    const numbered = () => {
        const width = String(first + PAGE_LINES).length;
        return page().map((row, i) => `${first + i === target ? ">" : " "}${String(first + i + 1).padStart(width)}  ${row.length > MAX_LINE_CHARS ? `${row.slice(0, MAX_LINE_CHARS)}…` : row}`).join("\n");
    };
    const body = (): Equicord.UiNode => {
        if (UserStore.getCurrentUser()?.id !== userId) return { type: "text", text: "Account changed. Reopen the preview." };
        if (failed) return { type: "stack", gap: 8, children: [{ type: "text", text: status, color: "danger" }, { type: "button", id: "text-retry", label: "Retry", action: "retry" }] };
        if (!lines) return { type: "text", text: "Loading full attachment...", color: "muted" };
        const button = (label: string, action: string, disabled = false): Equicord.UiNode => ({ type: "button", id: `text-${action}`, label, action, disabled });
        return {
            type: "stack",
            gap: 12,
            children: [
                { type: "text", text: `${lines.length.toLocaleString()} lines · ${encoding} · Complete file`, size: 12, color: "muted" },
                {
                    type: "row",
                    gap: 8,
                    align: "center",
                    children: [
                        { type: "input", id: "text-query", value: query, placeholder: "Find in file (case sensitive)", action: "query" },
                        button("Previous", "find:-1", !query),
                        button("Find next", "find:1", !query),
                        { type: "input", id: "text-line", value: line, placeholder: "Line", action: "line" },
                        button("Go", "go", !line),
                    ],
                },
                {
                    type: "row",
                    gap: 8,
                    align: "center",
                    children: [
                        { type: "text", text: `Lines ${first + 1} to ${Math.min(first + PAGE_LINES, lines.length)} of ${lines.length.toLocaleString()}${status ? `. ${status}` : ""}`, size: 12, color: "muted", flexGrow: 1 },
                        button("First", "first", first === 0),
                        button("Previous section", "page:-1", first === 0),
                        button("Next section", "page:1", first + PAGE_LINES >= lines.length),
                        button("Last", "last", first + PAGE_LINES >= lines.length),
                    ],
                },
                { type: "slider", id: "text-font", value: font, markers: [10, 22], stickToMarkers: false, action: "font" },
                { type: "scroll", id: `text-${first}`, maxHeight: 460, children: [{ type: "code", text: numbered(), size: font }] },
            ],
        };
    };
    const show = (index: number) => {
        target = index;
        first = Math.max(0, index - CONTEXT_LINES);
    };
    const find = (step: number) => {
        const rows = lines!;
        const from = target < 0 ? first - Number(step > 0) : target;
        for (let i = 1; i <= rows.length; i++) {
            const at = (from + step * i + rows.length * 2) % rows.length;
            if (!rows[at].includes(query)) continue;
            show(at);
            status = `Match on line ${(at + 1).toLocaleString()}.`;
            return;
        }
        status = "No matches found.";
    };

    const modal = openModal({
        title: attachment.filename,
        size: "xl",
        body: body(),
        footer: [
            { label: "Copy section", action: "copy-page", variant: "secondary" },
            { label: "Copy full file", action: "copy", variant: "primary" },
        ],
        onAction(action, value) {
            if (UserStore.getCurrentUser()?.id !== userId) return void modal.update({ body: body() });
            if (action === "retry") return void load();
            if (!lines) return;
            const [kind, step] = action.split(":");
            if (kind === "copy" || kind === "copy-page") {
                status = !copyToClipboard?.(kind === "copy" ? text : page().join("\n")) ? "Could not copy the text." : kind === "copy" ? "Full file copied." : "Section copied.";
            } else if (kind === "query") query = value ?? "";
            else if (kind === "line") line = value ?? "";
            else if (kind === "find") find(Number(step));
            else if (kind === "font") font = Math.round(Number(value));
            else if (kind === "first" || kind === "last") {
                first = kind === "first" ? 0 : Math.floor((lines.length - 1) / PAGE_LINES) * PAGE_LINES;
                target = -1;
                status = "";
            } else if (kind === "page") {
                first = Math.max(0, first + Number(step) * PAGE_LINES);
                target = -1;
                status = "";
            } else {
                const number = Number(line);
                if (Number.isInteger(number) && number >= 1 && number <= lines.length) {
                    show(number - 1);
                    status = "";
                } else status = `Enter a line between 1 and ${lines.length.toLocaleString()}.`;
            }
            modal.update({ body: body() });
        },
    });

    function load() {
        failed = false;
        modal.update({ body: body() });
        loadText(attachment).then(loaded => {
            ({ text, encoding } = loaded);
            lines = text.split("\n");
        }, error => {
            failed = true;
            status = error.message;
        }).then(() => modal.update({ body: body() }));
    }

    load();
}

definePlugin({
    name: "TextFilePreview",
    description: "Open full text and code attachments with search, line numbers and copy controls.",
    authors: [DeadboltDevs.Zot],
    tags: ["Chat", "Utility"],
    settings,

    contextMenus: {
        message(children, { channelId, messageId }) {
            const message = channelId && messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
            if (previewable(message).length) children.push({
                id: "db-full-text-preview",
                label: "Preview full text file",
                children: previewable(message).map(attachment => ({ id: `db-text-${attachment.id}`, label: nameOf(attachment), onClick: () => openPreview(attachment) })),
            });
        },
    },

    start() {
        addMessageAccessory("TextFilePreview", ({ message }) => {
            const attachments = settings.store.showButton ? previewable(message) : [];
            return attachments.length ? {
                type: "row",
                gap: 8,
                wrap: true,
                children: attachments.map(attachment => ({ type: "button", id: `db-text-${attachment.id}`, label: `Full preview: ${nameOf(attachment)}`, action: `${message.channel_id}:${message.id}:${attachment.id}` })),
            } : null;
        }, undefined, async ({ action = "" }) => {
            const [channelId, messageId, id] = action.split(":");
            const attachment = previewable(await getContextMessage({ channelId, messageId })).find(a => a.id === id);
            if (attachment) openPreview(attachment);
        });
    },

    stop() {
        removeMessageAccessory("TextFilePreview");
    },
});
