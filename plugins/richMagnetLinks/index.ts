import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, native } = equicord;

const MAGNET_RE = /magnet:\?[^\s<>]+/gi;

interface ParsedMagnet {
    uri: string;
    name: string;
    hash: string | null;
    trackers: number;
}

function parseMagnet(uri: string): ParsedMagnet {
    let name = "unknown filename";
    let hash: string | null = null;
    let trackers = 0;

    try {
        const qIdx = uri.indexOf("?");
        if (qIdx !== -1) {
            const params = new URLSearchParams(uri.slice(qIdx + 1));
            const dn = params.get("dn");
            if (dn) {
                name = dn.trim() || name;
            }
            const xt = params.get("xt") ?? "";
            const btih = xt.match(/urn:btih:([a-fA-F0-9]{32,40}|[a-zA-Z2-7]{32})/i);
            const btmh = xt.match(/urn:btmh:([a-fA-F0-9]+)/i);
            hash = (btih?.[1] ?? btmh?.[1])?.toLowerCase() ?? null;
            trackers = params.getAll("tr").length;
        }
    } catch {
        // fallback to defaults
    }

    return { uri, name, hash, trackers };
}

function extractMagnets(content: unknown): ParsedMagnet[] {
    if (typeof content !== "string" || !/magnet:\?/i.test(content)) return [];
    MAGNET_RE.lastIndex = 0;
    const results: ParsedMagnet[] = [];
    let m: RegExpExecArray | null;
    while ((m = MAGNET_RE.exec(content)) !== null) {
        results.push(parseMagnet(m[0]));
    }
    return results;
}

function decorateMessage(msg: Record<string, any>) {
    const magnets = extractMagnets(msg?.content);
    if (!magnets.length) return;
    const existing = Array.isArray(msg.embeds) ? msg.embeds : [];
    if (existing.some((e: any) => e?.footer?.text === "Magnet Link")) return;

    const added = magnets.map(parsed => ({
        type: "rich",
        title: parsed.name,
        description: [
            parsed.hash ? `InfoHash: \`${parsed.hash}\`` : "",
            parsed.trackers > 0 ? `${parsed.trackers} tracker${parsed.trackers === 1 ? "" : "s"}` : "",
        ].filter(Boolean).join(" · ") || "Magnet URI",
        color: 0x5865f2,
        footer: { text: "Magnet Link" },
    }));
    return { ...msg, embeds: [...existing, ...added] };
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "RichMagnetLinks",
    description: "Renders magnet links like message links",
    authors: [
        { name: "cassie", id: "280411966126948353" },
        { name: "mochie", id: "1043599230247374869" },
        { name: "secp192k1", id: "477497542205243392" },
    ],
    tags: ["Appearance", "Chat"],

    start() {
        cleanups.push(
            ui.contextMenus.add("message", {
                id: "rich-magnet-open",
                label: "Open Magnet Link",
                icon: "icons/LinkExternalSmall.svg",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const magnets = extractMagnets(msg?.content);
                    if (!magnets.length) {
                        native.showToast?.("RichMagnetLinks: No magnet link in this message.", "warning");
                        return;
                    }
                    native.openExternal?.(magnets[0].uri);
                },
            }),
            ui.contextMenus.add("message", {
                id: "rich-magnet-copy",
                label: "Copy Magnet Link",
                icon: "icons/Copy.svg",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const magnets = extractMagnets(msg?.content);
                    if (!magnets.length) {
                        native.showToast?.("RichMagnetLinks: No magnet link in this message.", "warning");
                        return;
                    }
                    native.copyToClipboard?.(magnets.map(m => m.uri).join("\n"));
                    native.showToast?.(`Copied ${magnets.length} magnet link${magnets.length === 1 ? "" : "s"}.`, "success");
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    gatewayBefore: {
        MESSAGE_CREATE: decorateMessage,
        MESSAGE_UPDATE: decorateMessage,
    },
});
