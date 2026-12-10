import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

const Engines: Record<string, string> = {
    Google: "https://lens.google.com/uploadbyurl?url=",
    Yandex: "https://yandex.com/images/search?rpt=imageview&url=",
    SauceNAO: "https://saucenao.com/search.php?url=",
    IQDB: "https://iqdb.org/?url=",
    Bing: "https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:",
    TinEye: "https://www.tineye.com/search?url=",
    ImgOps: "https://imgops.com/start?url=",
};

const ENGINE_KEYS: Record<string, string> = Object.fromEntries(
    Object.entries(Engines).map(([name, url]) => [name.toLowerCase(), url]),
);

const MAX_CHANNELS = 200;
const lastImageByChannel = new Map<string, string>();
const cleanups: (() => void)[] = [];

function extractImageUrl(msg: Record<string, any> | undefined): string | null {
    if (!msg) return null;
    if (Array.isArray(msg.attachments)) {
        const att = msg.attachments.find((a: any) =>
            a?.content_type?.startsWith?.("image/")
            || /\.(png|jpe?g|gif|webp|avif|bmp)$/i.test(a?.filename ?? ""),
        );
        const attUrl = att?.url ?? att?.proxy_url;
        if (typeof attUrl === "string" && /^https?:\/\//i.test(attUrl)) return attUrl;
    }
    if (Array.isArray(msg.embeds)) {
        for (const embed of msg.embeds) {
            const url = embed?.image?.url ?? embed?.image?.proxy_url ?? embed?.thumbnail?.url ?? embed?.thumbnail?.proxy_url;
            if (typeof url === "string" && /^https?:\/\//i.test(url)) return url;
        }
    }
    if (typeof msg.content === "string") {
        const match = msg.content.match(/https?:\/\/\S+\.(?:png|jpe?g|gif|webp|avif|bmp)(?:\?\S*)?/i);
        if (match) return match[0];
    }
    return null;
}

function trackMessageImage(msg: Record<string, any>) {
    const ch = msg?.channel_id;
    if (typeof ch !== "string") return;
    const url = extractImageUrl(msg);
    if (!url) return;
    lastImageByChannel.delete(ch);
    lastImageByChannel.set(ch, url);
    if (lastImageByChannel.size > MAX_CHANNELS) {
        const oldest = lastImageByChannel.keys().next().value;
        if (oldest !== undefined) lastImageByChannel.delete(oldest);
    }
}

function searchImage(src: string, engineUrl: string) {
    native.openExternal?.(`${engineUrl}${encodeURIComponent(src)}`);
}

function searchAllEngines(src: string) {
    for (const url of Object.values(Engines)) {
        searchImage(src, url);
    }
}

async function resolveContextImage(event: Equicord.UiClickEvent): Promise<string | null> {
    const msg = await getContextMessage(event);
    const fromMsg = extractImageUrl(msg);
    if (fromMsg) return fromMsg;
    if (event.channelId) {
        const cached = lastImageByChannel.get(event.channelId);
        if (cached) return cached;
    }
    const clip = native.readClipboard?.()?.trim();
    if (clip && /^https?:\/\/\S+/i.test(clip)) return clip;
    return null;
}

definePlugin({
    name: "ReverseImageSearch",
    description: "Adds ImageSearch to image context menus",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    tags: ["Media", "Utility"],

    start() {
        for (const [name, baseUrl] of Object.entries(Engines)) {
            cleanups.push(
                ui.contextMenus.add("image-context", {
                    id: `search-image-${name}`,
                    label: `Search Image: ${name}`,
                    icon: "icons/MagnifyingGlass.svg",
                    async onClick(event) {
                        const src = await resolveContextImage(event);
                        if (!src) {
                            native.showToast?.("ReverseImageSearch: No image URL found.", "warning");
                            return;
                        }
                        searchImage(src, baseUrl);
                    },
                }),
            );
        }

        cleanups.push(
            ui.contextMenus.add("image-context", {
                id: "search-image-all",
                label: "Search Image: All",
                icon: "icons/LinkExternalSmall.svg",
                async onClick(event) {
                    const src = await resolveContextImage(event);
                    if (!src) {
                        native.showToast?.("ReverseImageSearch: No image URL found.", "warning");
                        return;
                    }
                    searchAllEngines(src);
                },
            }),
            ui.contextMenus.add("message", {
                id: "search-image-google",
                label: "Search Image (Google)",
                icon: "icons/MagnifyingGlass.svg",
                async onClick(event) {
                    const src = await resolveContextImage(event);
                    if (!src) {
                        native.showToast?.("ReverseImageSearch: No image found in this message.", "warning");
                        return;
                    }
                    searchImage(src, Engines.Google);
                },
            }),
            ui.contextMenus.add("message", {
                id: "search-image-all",
                label: "Search Image (All Engines)",
                icon: "icons/LinkExternalSmall.svg",
                async onClick(event) {
                    const src = await resolveContextImage(event);
                    if (!src) {
                        native.showToast?.("ReverseImageSearch: No image found in this message.", "warning");
                        return;
                    }
                    searchAllEngines(src);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        lastImageByChannel.clear();
    },

    gateway: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            trackMessageImage(msg);
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            trackMessageImage(msg);
        },
    },

    commands: [
        {
            name: "ris",
            description: "Reverse image search the latest image in this channel or a given URL",
            usage: "/ris [google|yandex|saucenao|iqdb|bing|tineye|imgops|all] [imageUrl]",
            execute(ctx) {
                const args = ctx.args;
                let engineKey = "google";
                let imgUrl: string | undefined;

                if (args[0]) {
                    const firstLower = args[0].toLowerCase();
                    if (firstLower === "all" || firstLower in ENGINE_KEYS) {
                        engineKey = firstLower;
                        if (args[1] && /^https?:\/\/\S+$/i.test(args[1])) imgUrl = args[1];
                    } else if (/^https?:\/\/\S+$/i.test(args[0])) {
                        imgUrl = args[0];
                    }
                }

                imgUrl ??= lastImageByChannel.get(ctx.channelId);
                if (!imgUrl) {
                    const recent = stores.messages(ctx.channelId, 30);
                    for (let i = recent.length - 1; i >= 0; i--) {
                        const found = extractImageUrl(recent[i]);
                        if (found) {
                            imgUrl = found;
                            break;
                        }
                    }
                }
                if (!imgUrl) {
                    messages.sendBotMessage(
                        ctx.channelId,
                        "ReverseImageSearch: no recent image found in this channel (or pass an image URL).",
                    );
                    return { cancel: true };
                }

                if (engineKey === "all") {
                    searchAllEngines(imgUrl);
                } else {
                    searchImage(imgUrl, ENGINE_KEYS[engineKey] ?? Engines.Google);
                }
                return { cancel: true };
            },
        },
    ],
});
