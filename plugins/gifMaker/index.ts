import { fetchAllGoogleFonts, getCachedGoogleFonts } from "./fonts";
import { type CaptionMode, DEFAULT_OPTIONS, type MediaInfo } from "./types";
import {
    computeSpeechbubbleGeometry,
    estimateCaptionLayout,
    getInitialSize,
    GIF_EXT_RE,
    MEDIA_EXT_RE,
    MEDIA_TYPES,
    VIDEO_EXT_RE,
} from "./utils/contextMenu";
import {
    collectCandidateUrls,
    ensureGifUrl,
    isAllowedMediaHost,
    isLikelyVideoUrl,
    normalizeUrl,
    orderCandidateUrls,
    resolveMediaUrl,
    stripDiscordFormatParam,
} from "./utils/gifPicker";

const { OptionType, definePlugin, definePluginSettings, migratePluginSettings, ui, stores, native, RestAPI } = equicord;

const settings = definePluginSettings({
    lastWidth: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.width,
        hidden: true,
        description: "",
    },
    lastHeight: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.height,
        hidden: true,
        description: "",
    },
    lastCaptionMode: {
        type: OptionType.STRING,
        default: DEFAULT_OPTIONS.captionMode,
        hidden: true,
        description: "",
    },
    lastCaptionText: {
        type: OptionType.STRING,
        default: DEFAULT_OPTIONS.captionText,
        hidden: true,
        description: "",
    },
    lastCaptionSize: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.captionSize,
        hidden: true,
        description: "",
    },
    lastFontFamily: {
        type: OptionType.STRING,
        default: DEFAULT_OPTIONS.fontFamily,
        hidden: true,
        description: "",
    },
    lastBubbleTipBase: {
        type: OptionType.NUMBER,
        default: DEFAULT_OPTIONS.bubbleTipBase,
        hidden: true,
        description: "",
    },
    maxWidth: {
        type: OptionType.NUMBER,
        default: 1024,
        description: "Maximum auto-fit width.",
    },
    maxHeight: {
        type: OptionType.NUMBER,
        default: 576,
        description: "Maximum auto-fit height.",
    },
});

const cleanups: Array<() => void> = [];
const CAPTION_MODES: readonly CaptionMode[] = ["none", "caption", "speechbubble"];
const CAPTION_LABELS: Record<CaptionMode, string> = {
    none: "None",
    caption: "Caption",
    speechbubble: "Bubble",
};

let lastTipX = DEFAULT_OPTIONS.bubbleTipX;
let lastTipY = DEFAULT_OPTIONS.bubbleTipY;

function currentCaptionMode(): CaptionMode {
    const raw = settings.store.lastCaptionMode;
    return CAPTION_MODES.includes(raw as CaptionMode) ? (raw as CaptionMode) : DEFAULT_OPTIONS.captionMode;
}

function resolveInitialSize(sourceWidth?: number, sourceHeight?: number): [number, number] {
    return getInitialSize(
        Number(settings.store.maxWidth || 1024),
        Number(settings.store.maxHeight || 576),
        sourceWidth,
        sourceHeight,
        Number(settings.store.lastWidth || DEFAULT_OPTIONS.width),
        Number(settings.store.lastHeight || DEFAULT_OPTIONS.height),
    );
}

async function extractMediaInfo(event: Equicord.UiClickEvent, fromGifPicker = false): Promise<MediaInfo | null> {
    if (fromGifPicker) {
        const candidates = collectCandidateUrls(event);
        const directUrl = typeof event.value === "string" ? event.value : null;
        if (directUrl) candidates.add(normalizeUrl(directUrl));
        const ordered = orderCandidateUrls(directUrl ? normalizeUrl(directUrl) : null, candidates);
        if (ordered.length > 0) {
            const first = ensureGifUrl(ordered[0]);
            const cleaned = stripDiscordFormatParam(first);
            return {
                url: cleaned,
                resolvedUrl: resolveMediaUrl(cleaned),
                isVideo: isLikelyVideoUrl(cleaned),
            };
        }
    }

    const msg = event.channelId && event.messageId
        ? (stores.message(event.channelId, event.messageId) ?? await RestAPI.get<Record<string, any>[]>({
            url: `/channels/${event.channelId}/messages`,
            query: { around: event.messageId, limit: 1 },
        }).then(res => res.body?.find(m => m.id === event.messageId)).catch(() => undefined))
        : undefined;

    if (Array.isArray(msg?.attachments)) {
        const att = msg.attachments.find((a: any) =>
            MEDIA_TYPES.some(t => a?.content_type?.startsWith(t))
            || MEDIA_EXT_RE.test(a?.proxy_url ?? a?.url ?? ""),
        );
        const url = att?.proxy_url || att?.url;
        if (typeof url === "string" && url) {
            return {
                url,
                resolvedUrl: resolveMediaUrl(url),
                isVideo: (String(att?.content_type || "").startsWith("video/") || VIDEO_EXT_RE.test(url)) && !GIF_EXT_RE.test(url),
                sourceWidth: att?.width,
                sourceHeight: att?.height,
            };
        }
    }

    const contentUrl = typeof msg?.content === "string"
        ? msg.content.match(/\bhttps?:\/\/\S+?\.gif(?:[?#][^\s.,;:!?)\]}"'»]*)?(?=$|\s|[,;:!?)\]}>"'»]|\.(?=\s|$))/i)?.[0]
        : undefined;
    if (contentUrl) {
        return { url: contentUrl, resolvedUrl: resolveMediaUrl(contentUrl), isVideo: false };
    }

    if (Array.isArray(msg?.embeds)) {
        for (const e of msg.embeds) {
            const img = e?.image ?? e?.thumbnail;
            const iurl = img?.proxy_url ?? img?.url;
            const gifUrl = [e?.url, iurl].find(u => typeof u === "string" && GIF_EXT_RE.test(u));
            if (gifUrl) {
                return {
                    url: gifUrl,
                    resolvedUrl: resolveMediaUrl(gifUrl),
                    isVideo: false,
                    sourceWidth: img?.width,
                    sourceHeight: img?.height,
                };
            }
            const vid = e?.video;
            const vurl = vid?.proxy_url ?? vid?.url;
            if (typeof vurl === "string" && vurl) {
                const gifCandidate = ensureGifUrl(vurl);
                const isStillVideo = isLikelyVideoUrl(gifCandidate);
                return {
                    url: gifCandidate,
                    resolvedUrl: resolveMediaUrl(gifCandidate),
                    isVideo: isStillVideo,
                    sourceWidth: vid?.width,
                    sourceHeight: vid?.height,
                };
            }
            if (typeof iurl === "string" && iurl) {
                return {
                    url: iurl,
                    resolvedUrl: resolveMediaUrl(iurl),
                    isVideo: false,
                    sourceWidth: img?.width,
                    sourceHeight: img?.height,
                };
            }
        }
    }

    if (event.value && /^https?:\/\/\S+$/i.test(event.value)) {
        const raw = stripDiscordFormatParam(ensureGifUrl(event.value));
        return {
            url: raw,
            resolvedUrl: resolveMediaUrl(raw),
            isVideo: VIDEO_EXT_RE.test(raw) && !GIF_EXT_RE.test(raw),
        };
    }
    return null;
}

function formatMakerSummary(info: MediaInfo | null, width: number, height: number): string[] {
    const mode = currentCaptionMode();
    const fontFamily = settings.store.lastFontFamily || DEFAULT_OPTIONS.fontFamily;
    const captionSize = Number(settings.store.lastCaptionSize || DEFAULT_OPTIONS.captionSize);
    const captionText = settings.store.lastCaptionText || "";
    const tipBase = Number(settings.store.lastBubbleTipBase ?? DEFAULT_OPTIONS.bubbleTipBase);

    const lines = [
        `Source: ${info ? `${info.resolvedUrl} (${info.isVideo ? "video" : "image"}, host ${isAllowedMediaHost(info.resolvedUrl) ? "allowed" : "external"})` : "No media URL detected in context"}`,
        `Dimensions: ${width}×${height} (max auto-fit ${settings.store.maxWidth}×${settings.store.maxHeight})`,
        `Caption mode: ${CAPTION_LABELS[mode]} (${mode})`,
    ];

    if (mode === "caption") {
        const layout = estimateCaptionLayout(captionText, captionSize, width);
        lines.push(
            `Text: ${captionText ? `"${captionText}"` : "(empty)"}`,
            `Font: ${fontFamily} @ ${captionSize.toFixed(0)}px (${getCachedGoogleFonts().length} Google Fonts indexed)`,
        );
        if (layout.captionHeight > 0) {
            lines.push(`Output height with caption: ${width}×${height + layout.captionHeight} (${layout.lines.length} line(s), +${layout.captionHeight}px)`);
        }
    } else if (mode === "speechbubble") {
        const geom = computeSpeechbubbleGeometry(width, height, lastTipX, lastTipY, tipBase);
        lines.push(
            `Tip Base: ${Math.round(tipBase * 100)}% | Tip: (${geom.tip[0]}, ${geom.tip[1]}) | Base: (${geom.base1[0]},${geom.base1[1]})–(${geom.base2[0]},${geom.base2[1]})`,
        );
    }

    return lines;
}

async function openGifMakerModal(modeLabel: string, event: Equicord.UiClickEvent, fromGifPicker = false): Promise<void> {
    const info = await extractMediaInfo(event, fromGifPicker);
    if (info) {
        native.copyToClipboard?.(info.resolvedUrl);
    }
    const [width, height] = resolveInitialSize(info?.sourceWidth, info?.sourceHeight);
    const mode = currentCaptionMode();
    const nextMode = CAPTION_MODES[(CAPTION_MODES.indexOf(mode) + 1) % CAPTION_MODES.length];

    const lines = formatMakerSummary(info, width, height);
    if (info) lines.push("", "Resolved media URL copied to clipboard.");

    ui.modals.confirm({
        title: `GifMaker — ${modeLabel}`,
        body: lines.join("\n"),
        confirmText: `Switch Mode → ${CAPTION_LABELS[nextMode]}`,
        onConfirm() {
            settings.store.lastCaptionMode = nextMode;
            settings.store.lastWidth = width;
            settings.store.lastHeight = height;
            native.showToast?.(`GifMaker: caption mode set to ${CAPTION_LABELS[nextMode]} (${width}×${height})`, "success");
        },
    });
}

migratePluginSettings("GifMaker", "gifMaker");
definePlugin({
    name: "GifMaker",
    description: "Create and caption GIFs from any media in chat or the GIF picker.",
    tags: ["Emotes", "Media"],
    authors: [
        { name: "Leon135", id: "309275452231385088" },
        { name: "Benjii", id: "463702169443368970" },
    ],
    settings,

    start() {
        void fetchAllGoogleFonts();
        cleanups.push(
            ui.contextMenus.add("message", {
                icon: "icons/Gif.svg",
                id: "vc-gifmaker",
                label: "Make GIF",
                onClick(event) {
                    void openGifMakerModal("Make GIF", event);
                },
            }),
            ui.contextMenus.add("image-context", {
                icon: "icons/Gif.svg",
                id: "vc-gifmaker",
                label: "Make GIF",
                onClick(event) {
                    void openGifMakerModal("Make GIF", event);
                },
            }),
            ui.contextMenus.add("gif-picker", {
                icon: "icons/Remix.svg",
                id: "gif-maker-edit",
                label: "Edit GIF",
                onClick(event) {
                    void openGifMakerModal("Edit GIF", event, true);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
