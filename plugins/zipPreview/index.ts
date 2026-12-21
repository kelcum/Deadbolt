import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { MessageStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import definePlugin from "@utils/types";

const MAX_ZIP_BYTES = 50 * 1024 * 1024;
const MAX_ENTRIES = 1000;
const DISCORD_ATTACHMENT_HOSTS = new Set(["cdn.discordapp.com", "media.discordapp.net"]);

function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes < 0) return "unknown size";
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(2)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
}

function isZipAttachment(att: Record<string, any>): boolean {
    const name = String(att?.filename ?? "");
    const ct = String(att?.content_type ?? "").toLowerCase();
    return /\.zip$/i.test(name) || ct === "application/zip" || ct === "application/x-zip-compressed";
}

function isValidDiscordAttachmentPath(path: string): boolean {
    if (
        path.includes("\\")
        || path.includes("..")
        || path.includes("://")
        || path.startsWith("/")
        || path.startsWith("//")
    ) {
        return false;
    }
    const parts = path.split("/");
    return parts.length >= 3
        && /^\d+$/.test(parts[0])
        && /^\d+$/.test(parts[1])
        && parts.slice(2).every(part => part.length > 0);
}

function getDiscordAttachmentPath(raw: string): string | null {
    try {
        const parsed = new URL(raw);
        if (parsed.protocol !== "https:") return null;
        if (!DISCORD_ATTACHMENT_HOSTS.has(parsed.hostname)) return null;
        if (!parsed.pathname.startsWith("/attachments/")) return null;
        const attachmentPath = parsed.pathname.slice("/attachments/".length);
        if (!isValidDiscordAttachmentPath(attachmentPath)) return null;
        return `${attachmentPath}${parsed.search}`;
    } catch {
        return null;
    }
}

function isSafeHttpsUrl(raw: string): boolean {
    try {
        const parsed = new URL(raw);
        if (parsed.protocol !== "https:") return false;
        if (DISCORD_ATTACHMENT_HOSTS.has(parsed.hostname)) {
            return getDiscordAttachmentPath(raw) !== null;
        }
        return true;
    } catch {
        return false;
    }
}

type ZipState =
    | { status: "pending"; }
    | { status: "resolved"; entries: { path: string; size: number; }[]; truncated: boolean; }
    | { status: "rejected"; message: string; };

const zipCache = new Map<string, ZipState>();
const openPaths = new Map<string, string>();

async function loadZip(url: string, size: number): Promise<ZipState> {
    if (size > MAX_ZIP_BYTES) throw new Error("ZIP is too large to preview.");
    const response = await fetch(url);
    if (!response.ok) throw new Error("Could not fetch ZIP.");
    const bytes = await response.bytes();
    if (bytes.byteLength > MAX_ZIP_BYTES) throw new Error("ZIP is too large to preview.");

    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let offset = -1;
    for (let i = bytes.byteLength - 22; i >= Math.max(0, bytes.byteLength - 65557); i--) {
        if (view.getUint32(i, true) === 0x06054b50) {
            offset = i;
            break;
        }
    }
    if (offset < 0) throw new Error("Failed to preview ZIP.");
    const count = view.getUint16(offset + 10, true);
    offset = view.getUint32(offset + 16, true);
    const decoder = new TextDecoder();
    const entries: { path: string; size: number; }[] = [];
    for (let i = 0; i < count && offset + 46 <= bytes.byteLength && view.getUint32(offset, true) === 0x02014b50; i++) {
        const nameLength = view.getUint16(offset + 28, true);
        const path = decoder.decode(bytes.subarray(offset + 46, offset + 46 + nameLength)).replace(/^\/+/, "").replaceAll("\\", "/");
        if (!path.endsWith("/")) entries.push({ path, size: view.getUint32(offset + 24, true) });
        offset += 46 + nameLength + view.getUint16(offset + 30, true) + view.getUint16(offset + 32, true);
    }
    entries.sort((a, b) => a.path.localeCompare(b.path));
    return { status: "resolved", entries: entries.slice(0, MAX_ENTRIES), truncated: entries.length > MAX_ENTRIES };
}

function renderZipContent(state: ZipState | undefined, path: string, base: string): Equicord.UiNode[] {
    if (!state || state.status === "pending") return [{ type: "text", text: "Loading ZIP preview...", color: "muted" }];
    if (state.status === "rejected") return [{ type: "text", text: state.message, color: "muted" }];
    if (!state.entries.length) return [{ type: "text", text: "This ZIP is empty.", color: "muted" }];

    const prefix = path ? `${path}/` : "";
    const dirs = new Set<string>();
    const files: { path: string; size: number; }[] = [];
    for (const entry of state.entries) {
        if (!entry.path.startsWith(prefix)) continue;
        const rest = entry.path.slice(prefix.length);
        const slash = rest.indexOf("/");
        if (slash === -1) files.push(entry);
        else dirs.add(rest.slice(0, slash));
    }

    const parts = path ? path.split("/") : [];
    return [
        {
            type: "row",
            gap: 4,
            align: "center",
            wrap: true,
            children: [
                { type: "icon", icon: "icons/Folder.svg", size: 16, color: "muted" },
                path
                    ? { type: "button", id: `${base}:nav:`, label: "/", size: "small", variant: "secondary", action: `${base}:nav:` }
                    : { type: "text", text: "/", color: "muted" },
                ...parts.map((part, i): Equicord.UiNode => i === parts.length - 1
                    ? { type: "text", text: `${part}/`, color: "muted" }
                    : { type: "button", id: `${base}:nav:${parts.slice(0, i + 1).join("/")}`, label: part, size: "small", variant: "secondary", action: `${base}:nav:${parts.slice(0, i + 1).join("/")}` }),
            ],
        },
        ...(state.truncated ? [{ type: "text" as const, text: `Only showing first ${MAX_ENTRIES} entries.`, color: "muted" }] : []),
        ...(!dirs.size && !files.length ? [{ type: "text" as const, text: "This folder is empty.", color: "muted" }] : []),
        ...[...dirs].sort().map((dir): Equicord.UiNode => ({ type: "button", id: `${base}:nav:${prefix}${dir}`, label: `${dir}/`, size: "small", variant: "secondary", action: `${base}:nav:${prefix}${dir}` })),
        ...files.map((entry): Equicord.UiNode => ({
            type: "row",
            gap: 4,
            children: [
                { type: "text", text: entry.path.slice(prefix.length) },
                { type: "text", text: `(${formatBytes(entry.size)})`, color: "muted" },
            ],
        })),
    ];
}

definePlugin({
    name: "ZipPreview",
    description: "Previews ZIP contents inside file attachments.",
    tags: ["Chat", "Utility"],
    authors: [EquicordDevs.justjxke],

    start() {
        addMessageAccessory("ZipPreview", ({ message, channelId, messageId }) => {
            const attachments: Record<string, any>[] = Array.isArray(message.attachments) ? message.attachments : [];
            const archives = attachments.filter(isZipAttachment);
            if (archives.length === 0) return null;
            return {
                type: "stack",
                gap: 4,
                children: archives.map((archive, i): Equicord.UiNode => {
                    const base = `${channelId}:${messageId}:${i}`;
                    const path = openPaths.get(base);
                    const toggle: Equicord.UiNode = {
                        type: "button",
                        id: `${base}:toggle`,
                        label: "",
                        icon: path === undefined ? "icons/ChevronSmallDown.svg" : "icons/ChevronSmallUp.svg",
                        tooltip: path === undefined ? "Expand ZIP preview" : "Collapse ZIP preview",
                        action: `${base}:toggle`,
                    };
                    if (path === undefined) return toggle;
                    return {
                        type: "stack",
                        gap: 4,
                        children: [...renderZipContent(zipCache.get(String(archive?.url || archive?.proxy_url || "")), path, base), toggle],
                    };
                }),
            };
        }, undefined, event => {
            const [channelId, messageId, index, kind, ...rest] = (event.action ?? "").split(":");
            const base = `${channelId}:${messageId}:${index}`;
            if (kind === "nav") {
                openPaths.set(base, rest.join(":"));
                updateMessage(channelId, messageId);
                return;
            }
            if (openPaths.delete(base)) {
                updateMessage(channelId, messageId);
                return;
            }
            const attachments = MessageStore.getMessage(channelId, messageId)?.attachments;
            const archive = Array.isArray(attachments) ? attachments.filter(isZipAttachment)[Number(index)] : undefined;
            if (!archive) return;
            const url = String(archive.url || archive.proxy_url || "");
            if (zipCache.has(url)) {
                openPaths.set(base, "");
                updateMessage(channelId, messageId);
                return;
            }
            if (!isSafeHttpsUrl(url)) {
                zipCache.set(url, { status: "rejected", message: "Invalid Discord attachment path" });
                openPaths.set(base, "");
                updateMessage(channelId, messageId);
                return;
            }
            confirmAction({
                title: "Preview ZIP attachment",
                body: `Discord is about to fetch this ZIP attachment for preview.\n\nAttachment: ${String(archive.filename || "archive.zip")}\n\nIf you did not request this intentionally, choose Cancel.`,
                confirmText: "Preview ZIP",
                async onConfirm() {
                    zipCache.set(url, { status: "pending" });
                    openPaths.set(base, "");
                    updateMessage(channelId, messageId);
                    try {
                        zipCache.set(url, await loadZip(url, Number(archive.size)));
                    } catch (error) {
                        zipCache.set(url, { status: "rejected", message: error instanceof Error ? error.message : "Failed to preview ZIP." });
                    }
                    updateMessage(channelId, messageId);
                },
            });
        });
    },

    stop() {
        removeMessageAccessory("ZipPreview");
        zipCache.clear();
        openPaths.clear();
    },
});
