import { MessageStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openExternal, showToast } from "@utils/native";
import definePlugin from "@utils/types";

import { getContextMessage } from "../viewRaw/messageContext";

const LINES = 200;
const MAX_TEXT = 2 * 1024 * 1024;
const MAX_ARCHIVE = 10 * 1024 * 1024;
const TEXT = /\.(?:txt|log|lua|luau|js|mjs|cjs|jsx|ts|tsx|json|jsonc|py|rb|rs|go|java|kt|c|h|cc|cpp|hpp|cs|swift|sh|ps1|bat|cmd|md|html?|css|scss|xml|svg|ya?ml|toml|ini|cfg|conf|csv|tsv|sql|php|diff|patch|vue|svelte|env)$/i;
const ARCHIVE = /\.(?:zip|docx|xlsx|pptx|odt|ods|odp|jar|epub)$/i;

type Attachment = Record<string, any>;

interface ArchiveEntry {
    name: string;
    bytes: number;
    directory: boolean;
}

let modal: Equicord.CustomModalHandle | undefined;

function kind({ filename, content_type = "", width, height }: Attachment) {
    if (TEXT.test(filename) || content_type.startsWith("text/")) return "Text / code";
    if (content_type.startsWith("audio/") || content_type.startsWith("video/")) return "Audio / video";
    if (/\.pdf$/i.test(filename)) return "PDF";
    if (ARCHIVE.test(filename)) return "Archive / document package";
    if (/^image\/(?:png|jpeg|gif|webp|avif|bmp)$/i.test(content_type) && width && height) return "Image";
    return "Other file";
}

const label = ({ filename }: Attachment) => filename.startsWith("SPOILER_") ? "Spoiler attachment" : filename;

function attachmentUrl(value: string) {
    const url = URL.parse(value);
    return url?.protocol === "https:" && /^(?:cdn\.discordapp\.com|media\.discordapp\.net)$/.test(url.hostname);
}

function archiveDirectory(bytes: Uint8Array): ArchiveEntry[] {
    const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const min = Math.max(0, data.byteLength - 22 - 65535);
    let end = data.byteLength - 22;
    for (; end >= min; end--) if (data.getUint32(end, true) === 0x06054b50 && end + 22 + data.getUint16(end + 20, true) === data.byteLength) break;
    if (end < min) throw new Error("No valid ZIP directory was found.");
    const disk = data.getUint16(end + 4, true), directoryDisk = data.getUint16(end + 6, true);
    const diskCount = data.getUint16(end + 8, true), count = data.getUint16(end + 10, true);
    const length = data.getUint32(end + 12, true), start = data.getUint32(end + 16, true);
    if (disk || directoryDisk || diskCount !== count || count > 10000 || start === 0xffffffff || length === 0xffffffff || start + length > end) throw new Error("This ZIP format or directory size is unsupported.");
    const entries: ArchiveEntry[] = [];
    let pos = start;
    for (let i = 0; i < count; i++) {
        if (pos + 46 > start + length || data.getUint32(pos, true) !== 0x02014b50) throw new Error("ZIP directory is incomplete.");
        const compressed = data.getUint32(pos + 20, true), size = data.getUint32(pos + 24, true);
        const nameSize = data.getUint16(pos + 28, true), extraSize = data.getUint16(pos + 30, true), commentSize = data.getUint16(pos + 32, true);
        const next = pos + 46 + nameSize + extraSize + commentSize;
        if (!nameSize || next > start + length || compressed === 0xffffffff || size === 0xffffffff) throw new Error("Unsupported ZIP entry.");
        const name = new TextDecoder().decode(bytes.subarray(pos + 46, pos + 46 + nameSize));
        entries.push({ name, bytes: size, directory: name.endsWith("/") });
        pos = next;
    }
    return entries;
}

async function download({ url, size }: Attachment, limit: number) {
    if (size > limit) throw new Error(`This file is over the ${limit / 1024 / 1024} MB preview limit.`);
    const response = await fetch(url);
    if (!response.ok) throw new Error(`Couldn't open this file (HTTP ${response.status}). Its link may have expired.`);
    return response.bytes();
}

function preview(attachment: Attachment, back: () => void) {
    const type = kind(attachment);
    const name = label(attachment);
    let text: string[] | undefined;
    let entries: ArchiveEntry[] | undefined;
    let error = "";
    let query = "";
    let limit = 100;

    const body = (): Equicord.UiNode => {
        if (type === "Image") {
            const scale = Math.min(700 / attachment.width, 460 / attachment.height, 1);
            return { type: "image", src: attachment.url, width: Math.round(attachment.width * scale), height: Math.round(attachment.height * scale) };
        }
        if (error) return { type: "text", text: error, color: "danger" };
        if (text) {
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "scroll", id: "file-text", maxHeight: 420, children: [{ type: "code", text: text.slice(0, LINES).join("\n") }] },
                    ...(text.length > LINES ? [{ type: "text" as const, text: `Showing the first ${LINES} of ${text.length} lines.`, size: 12, color: "muted" }] : []),
                ],
            };
        }
        if (!entries) return { type: "text", text: type === "Text / code" ? "Loading the file..." : "Reading archive directory...", color: "muted" };
        const matches = entries.filter(e => e.name.toLowerCase().includes(query.toLowerCase()));
        return {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: "Directory inspection only. Files are not extracted or executed. Office document contents are not rendered.", size: 14 },
                { type: "input", id: "file-archive-search", value: query, placeholder: "Filter archive entries", action: "search" },
                {
                    type: "scroll",
                    id: "file-archive",
                    maxHeight: 360,
                    gap: 6,
                    children: [
                        ...matches.slice(0, limit).map((entry): Equicord.UiNode => ({
                            type: "row",
                            gap: 12,
                            justify: "between",
                            children: [
                                { type: "text", text: entry.name.slice(0, 200), size: 14, flexGrow: 1 },
                                { type: "text", text: entry.directory ? "Folder" : `${entry.bytes.toLocaleString()} bytes`, size: 12, color: "muted" },
                            ],
                        })),
                        ...(matches.length > limit ? [{ type: "button" as const, id: "file-more", label: "Show more", action: "more" }] : []),
                    ],
                },
                { type: "text", text: `${matches.length} of ${entries.length} entries`, size: 12, color: "muted" },
            ],
        };
    };

    const view = openModal({
        title: name,
        size: "xl",
        body: body(),
        footer: [
            { label: "Back", action: "back", variant: "secondary" },
            { label: "Open in browser", action: "browser", variant: "secondary" },
        ],
        onAction(action, value) {
            if (action === "back") return back();
            if (action === "browser") return openExternal?.(attachment.url);
            if (action === "more") limit += 100;
            else {
                query = value ?? "";
                limit = 100;
            }
            view.update({ body: body() });
        },
    });
    modal = view;
    if (type === "Image") return;

    download(attachment, type === "Text / code" ? MAX_TEXT : MAX_ARCHIVE).then(bytes => {
        if (type !== "Text / code") entries = archiveDirectory(bytes);
        else {
            const decoded = new TextDecoder().decode(bytes);
            if (decoded.includes("\0")) throw new Error("This file looks like binary data, not text.");
            text = decoded.split(/\r?\n/);
        }
    }).catch(e => {
        error = e instanceof Error ? e.message : "Could not preview this file.";
    }).then(() => view.update({ body: body() }));
}

function explore(files: Attachment[]) {
    let query = "";
    let filter = "All files";
    let status = "";
    const types = ["All files", ...new Set(files.map(kind))];

    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 10,
        children: [
            { type: "input", id: "file-search", value: query, placeholder: "Search filenames", action: "search" },
            { type: "select", id: "file-type", value: filter, options: types.map(t => ({ label: t, value: t })), action: "filter" },
            {
                type: "scroll",
                id: "file-list",
                maxHeight: 360,
                gap: 8,
                children: files.flatMap((a, i): Equicord.UiNode[] => (filter !== "All files" && filter !== kind(a)) || !label(a).toLowerCase().includes(query.toLowerCase()) ? [] : [{
                    type: "row",
                    gap: 12,
                    align: "center",
                    justify: "between",
                    children: [
                        {
                            type: "stack",
                            gap: 2,
                            flexGrow: 1,
                            children: [
                                { type: "text", text: label(a).slice(0, 200), weight: 600 },
                                { type: "text", text: `${kind(a)} · ${(a.size / 1024).toFixed(1)} KiB`, size: 12, color: "muted" },
                            ],
                        },
                        { type: "button", id: `file-preview-${i}`, label: "Preview", disabled: kind(a) === "Other file", action: `preview:${i}` },
                    ],
                }]),
            },
            ...(status ? [{ type: "text" as const, text: status, size: 12, color: "muted" }] : []),
        ],
    });

    const show = () => {
        const view = openModal({
            title: "File explorer",
            size: "lg",
            body: body(),
            footer: [{ label: "Close", action: "close", variant: "primary" }],
            onAction(action, value) {
                const [type, index] = action.split(":");
                if (type === "close") return void view.close();
                if (type === "search") query = value ?? "";
                else if (type === "filter") filter = value ?? "All files";
                else {
                    const attachment = files[Number(index)];
                    status = "";
                    if (kind(attachment) === "Audio / video" || kind(attachment) === "PDF") {
                        openExternal?.(attachment.url);
                        status = "Opened in your browser.";
                    } else return preview(attachment, show);
                }
                view.update({ body: body() });
            },
        });
        modal = view;
    };
    show();
}

async function open(channelId: string, messageId: string) {
    const message = await getContextMessage({ channelId, messageId });
    if (!message) return showToast?.("Could not load that message.", "critical");
    const files: Attachment[] = message.attachments?.filter((a: Attachment) => attachmentUrl(a.url)) ?? [];
    if (files.length) explore(files);
    else showToast?.("This message has no attachments to explore.");
}

definePlugin({
    name: "FileExplorer",
    description: "Browse and filter attachments on a message and preview images, text files and archive directories.",
    authors: [DeadboltDevs.Zot],
    tags: ["Media", "Utility"],

    contextMenus: {
        message(children, { channelId, messageId }) {
            if (!channelId || !messageId) return;
            const cached = MessageStore.getMessage(channelId, messageId);
            if (cached && !cached.attachments?.length) return;
            children.push([{ id: "vc-file-explorer", label: "Explore attachments", onClick: () => open(channelId, messageId) }]);
        },
    },

    stop() {
        modal?.close();
        modal = undefined;
    },
});
