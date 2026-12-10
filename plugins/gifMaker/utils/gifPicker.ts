const URL_KEYWORDS = ["url", "src", "proxy"];
const URL_CONTAINER_KEYS = ["gif", "media", "image", "video", "thumbnail", "preview", "result", "item"];

export const ALLOWED_MEDIA_HOSTS = new Set([
    "cdn.discordapp.com",
    "images-ext-1.discordapp.net",
    "images-ext-2.discordapp.net",
    "media.discordapp.net",
    "media.tenor.com",
    "tenor.com",
    "static.klipy.com",
    "media.giphy.com",
    "media0.giphy.com",
    "media1.giphy.com",
    "media2.giphy.com",
    "media3.giphy.com",
    "media4.giphy.com",
    "i.giphy.com",
]);

const MEDIA_PROXY_PARSER = /^https:\/\/(?:images-ext-\d+|cdn)\.discord(?:app|cdn)\.net\/external\/[^/]+\/(https?)\/(.+)$/i;

export function normalizeUrl(url: string): string {
    return url.startsWith("//") ? `https:${url}` : url;
}

export function looksLikeUrl(value: string): boolean {
    return value.startsWith("http://") || value.startsWith("https://") || value.startsWith("//");
}

export function isAllowedMediaHost(url: string): boolean {
    try {
        return ALLOWED_MEDIA_HOSTS.has(new URL(url).hostname);
    } catch {
        return false;
    }
}

export function collectCandidateUrls(source: unknown, depth = 0, out = new Set<string>()): Set<string> {
    if (!source || depth > 2) return out;

    if (typeof source === "string") {
        if (looksLikeUrl(source)) out.add(normalizeUrl(source));
        return out;
    }

    if (Array.isArray(source)) {
        for (const entry of source) collectCandidateUrls(entry, depth + 1, out);
        return out;
    }

    if (typeof source !== "object") return out;

    for (const [key, value] of Object.entries(source as Record<string, unknown>)) {
        const keyLower = key.toLowerCase();

        if (typeof value === "string") {
            if (looksLikeUrl(value) && URL_KEYWORDS.some(keyword => keyLower.includes(keyword))) {
                out.add(normalizeUrl(value));
            }
            continue;
        }

        if (value && typeof value === "object" && URL_CONTAINER_KEYS.some(keyword => keyLower.includes(keyword))) {
            collectCandidateUrls(value, depth + 1, out);
        }
    }

    return out;
}

export function scoreUrl(url: string): number {
    try {
        const { host } = new URL(url);
        let score = 0;
        if (host.endsWith("discordapp.net") || host.endsWith("discordapp.com")) score += 100;
        if (host.includes("images-ext")) score += 20;
        if (host.includes("media.discordapp.net") || host.includes("cdn.discordapp.com")) score += 10;
        if (host.endsWith("klipy.com")) score += 5;
        if (host.endsWith("tenor.com")) score += 5;
        return score;
    } catch {
        return 0;
    }
}

function mediaExtScore(url: string): number {
    const path = url.split(/[?#]/, 1)[0].toLowerCase();
    if (/\.(gif|webp|mp4|webm|m4v)$/.test(path)) return 2;
    if (/\.(png|jpe?g)$/.test(path)) return 1;
    return 0;
}

export function orderCandidateUrls(preferred: string | null, candidates: Set<string>): string[] {
    return Array.from(candidates).sort((a, b) =>
        mediaExtScore(b) - mediaExtScore(a)
        || (a === preferred ? -1 : b === preferred ? 1 : 0)
        || scoreUrl(b) - scoreUrl(a),
    );
}

export function isLikelyVideoUrl(url: string): boolean {
    return /\.(webm|mp4|m4v)(\?|$)/i.test(url);
}

export function ensureGifUrl(url: string): string {
    if (/\.gif(\?|$)/i.test(url)) return url;
    try {
        const parsed = new URL(url);
        const host = parsed.hostname;

        if (host.includes("tenor.com")) {
            const segs = parsed.pathname.split("/").filter(Boolean);
            const file = segs[segs.length - 1];
            if (!file || !/\.mp4$/i.test(file)) return url;

            const id = segs[segs.length - 2];
            const gifId = id?.replace(/Po$/, "d").replace(/P1$/, "AM");
            if (!id || gifId === id) return url;

            segs[segs.length - 2] = gifId;
            segs[segs.length - 1] = file.replace(/\.mp4$/i, ".gif");
            parsed.pathname = "/" + segs.join("/");
            return parsed.href;
        }

        if (host.includes("giphy.com")) {
            const last = parsed.pathname.split("/").filter(Boolean).pop();
            const gifId = last?.split("-").pop() ?? "";
            if (/^[A-Za-z0-9]{10,}$/.test(gifId)) return `https://i.giphy.com/${gifId}.gif`;
        }
    } catch { /* ignore invalid URL */ }
    return url;
}

export function stripDiscordFormatParam(url: string): string {
    try {
        const parsed = new URL(url);
        if (/discord(app)?\.(com|net|gg)/i.test(parsed.hostname)) {
            parsed.searchParams.delete("format");
            parsed.searchParams.delete("animated");
            parsed.searchParams.delete("width");
            parsed.searchParams.delete("height");
        }
        return parsed.href;
    } catch {
        return url;
    }
}

export function resolveMediaUrl(url: string): string {
    const normalized = normalizeUrl(url);
    const stripped = stripDiscordFormatParam(normalized);
    const match = stripped.match(MEDIA_PROXY_PARSER);
    if (match) {
        try {
            return `${decodeURIComponent(match[1])}://${decodeURIComponent(match[2])}`;
        } catch {
            return stripped;
        }
    }
    return stripped;
}
