import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { definePluginSettings } from "@api/Settings";
import { MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const embedUrlRe = /(?:youtube(?:-nocookie)?\.com\/(?:embed\/|shorts\/|watch\?(?:[^#]*&)?v=)|youtu\.be\/)([a-zA-Z0-9_-]{11})/;

interface Branding {
    title?: string;
    thumb?: string;
}

interface SavedEmbedState {
    enabled: boolean;
    title?: string;
    thumbnail?: { url?: string; proxy_url?: string };
}

const cache = new Map<string, Branding>();
const inFlight = new Map<string, Promise<Branding | null>>();
const pendingMessages = new Map<string, Array<{ channelId: string; messageId: string }>>();
const toggledState = new Map<string, SavedEmbedState>();
let active = false;

function rememberToggleState(msgKey: string, state: SavedEmbedState): void {
    if (!toggledState.has(msgKey) && toggledState.size >= 500) {
        const oldest = toggledState.keys().next().value;
        if (oldest !== undefined) toggledState.delete(oldest);
    }
    toggledState.set(msgKey, state);
}

const settings = definePluginSettings({
    hideButton: {
        description: "Hides the Dearrow button from YouTube embeds",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
    replaceElements: {
        description: "Choose which elements of the embed will be replaced",
        type: OptionType.SELECT,
        restartNeeded: true,
        options: [
            { label: "Everything (Titles & Thumbnails)", value: 0, default: true },
            { label: "Titles", value: 1 },
            { label: "Thumbnails", value: 2 },
        ],
    },
    dearrowByDefault: {
        description: "Dearrow videos automatically",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: false,
    },
});

function extractVideoId(embed: Record<string, any>): string | null {
    if (!embed || embed.provider?.name !== "YouTube") return null;
    const src = embed.video?.url ?? embed.url;
    if (typeof src !== "string") return null;
    return embedUrlRe.exec(src)?.[1] ?? null;
}

function applyBranding(embed: Record<string, any>, branding: Branding, state: SavedEmbedState): boolean {
    let changed = false;
    if (branding.title && settings.store.replaceElements !== 2 && embed.title !== branding.title) {
        state.title = embed.title;
        embed.title = branding.title;
        changed = true;
    }
    if (branding.thumb && settings.store.replaceElements !== 1 && embed.thumbnail) {
        for (const field of ["url", "proxy_url"] as const) {
            if (embed.thumbnail[field] === branding.thumb) continue;
            state.thumbnail ??= {};
            state.thumbnail[field] = embed.thumbnail[field];
            embed.thumbnail[field] = branding.thumb;
            changed = true;
        }
    }
    return changed;
}

function applyBrandingToEmbeds(embeds: Record<string, any>[], msgKey?: string): boolean {
    let changed = false;
    for (let i = 0; i < embeds.length; i++) {
        const embed = embeds[i];
        const videoId = extractVideoId(embed);
        if (!videoId) continue;
        const branding = cache.get(videoId);
        if (!branding) continue;
        const key = msgKey && `${msgKey}:${i}:${videoId}`;
        const state = (key && toggledState.get(key)) || { enabled: true };
        if (!state.enabled || !applyBranding(embed, branding, state)) continue;
        if (key) rememberToggleState(key, state);
        changed = true;
    }
    return changed;
}

function applyPendingForVideo(videoId: string): void {
    const waiters = pendingMessages.get(videoId);
    if (!waiters || !active || !settings.store.dearrowByDefault) return;
    for (const { channelId, messageId } of waiters) {
        const msg = MessageStore.getMessage(channelId, messageId);
        if (!msg || !Array.isArray(msg.embeds)) continue;
        const cloned = msg.embeds.map((e: any) => ({
            ...e,
            thumbnail: e?.thumbnail ? { ...e.thumbnail } : e?.thumbnail,
        }));
        if (applyBrandingToEmbeds(cloned, `${channelId}:${messageId}`)) {
            updateMessage(channelId, messageId, { embeds: cloned });
        }
    }
}

async function fetchBranding(videoId: string): Promise<Branding | null> {
    if (cache.has(videoId)) return cache.get(videoId)!;
    const existing = inFlight.get(videoId);
    if (existing) return existing;

    const promise = (async (): Promise<Branding | null> => {
        try {
            const res = await fetch(`https://sponsor.ajay.app/api/branding?videoID=${videoId}`);
            if (!res.ok || !active) return null;
            const data = await res.json<any>();
            if (!data || !active) return null;
            const entry: Branding = {};
            const titleObj = data.titles?.[0];
            if (titleObj?.votes >= 0 && typeof titleObj.title === "string") {
                entry.title = titleObj.title.replace(/(^|\s)>(\S)/g, "$1$2");
            }
            const thumbObj = data.thumbnails?.[0];
            if (thumbObj?.votes >= 0 && typeof thumbObj.timestamp === "number") {
                entry.thumb = `https://dearrow-thumb.ajay.app/api/v1/getThumbnail?videoID=${videoId}&time=${thumbObj.timestamp}`;
            }
            if (cache.size >= 500) {
                const oldest = cache.keys().next().value;
                if (oldest !== undefined) cache.delete(oldest);
            }
            cache.set(videoId, entry);
            applyPendingForVideo(videoId);
            return entry;
        } catch {
            return null;
        } finally {
            inFlight.delete(videoId);
            pendingMessages.delete(videoId);
        }
    })();

    inFlight.set(videoId, promise);
    return promise;
}

function prefetchBranding(videoId: string, channelId?: string, messageId?: string): void {
    if (channelId && messageId) {
        const list = pendingMessages.get(videoId) ?? [];
        if (!list.some(item => item.channelId === channelId && item.messageId === messageId)) {
            list.push({ channelId, messageId });
            pendingMessages.set(videoId, list);
        }
    }
    if (cache.has(videoId) || inFlight.has(videoId)) return;
    void fetchBranding(videoId);
}

function applyDearrow(msg: Record<string, any>): boolean {
    if (!settings.store.dearrowByDefault || !Array.isArray(msg?.embeds)) return false;
    const { channel_id: channelId, id } = msg;
    for (const embed of msg.embeds) {
        const videoId = extractVideoId(embed);
        if (videoId && !cache.has(videoId)) prefetchBranding(videoId, channelId, id);
    }
    return applyBrandingToEmbeds(msg.embeds, channelId && id ? `${channelId}:${id}` : undefined);
}

definePlugin({
    name: "Dearrow",
    description: "Makes YouTube embed titles and thumbnails less sensationalist, powered by Dearrow",
    tags: ["Media", "Utility"],
    authors: [Devs.Ven],
    isVencord: true,
    settings,

    start() {
        active = true;
        if (settings.store.hideButton) return;
        addMessageAccessory("Dearrow", async ({ message, channelId, messageId }) => {
            const rows: Equicord.UiNode[] = [];
            for (const [index, embed] of (message.embeds ?? []).entries()) {
                const id = extractVideoId(embed);
                if (!id) continue;
                const branding = await fetchBranding(id);
                if (!active || !branding) continue;
                if (!(branding.title && settings.store.replaceElements !== 2)
                    && !(branding.thumb && embed.thumbnail && settings.store.replaceElements !== 1)) continue;
                const key = `${channelId}:${messageId}:${index}:${id}`;
                const enabled = toggledState.get(key)?.enabled;
                const label = enabled ? "Restore original" : "Dearrow";
                rows.push({
                    type: "button", id: `dearrow-${index}`, action: key, size: "small", variant: "secondary",
                    label: message.embeds.length > 1 ? `${label} ${index + 1}` : label,
                    tooltip: enabled ? toggledState.get(key)?.title : branding.title,
                });
            }
            return rows.length ? rows : null;
        }, undefined, ({ action }) => {
            if (!action) return;
            const [channelId, messageId, index, id] = action.split(":");
            const message = MessageStore.getMessage(channelId, messageId);
            if (!Array.isArray(message?.embeds)) return;
            const embed = message.embeds[Number(index)];
            const branding = cache.get(id);
            if (!branding || extractVideoId(embed) !== id) return;
            const embeds = message.embeds.slice();
            const next = { ...embed };
            const state = toggledState.get(action);
            if (state?.enabled) {
                if ("title" in state && next.title === branding.title) next.title = state.title;
                if (state.thumbnail && embed.thumbnail) {
                    next.thumbnail = { ...embed.thumbnail };
                    for (const field of ["url", "proxy_url"] as const) {
                        if (field in state.thumbnail && next.thumbnail[field] === branding.thumb) {
                            next.thumbnail[field] = state.thumbnail[field];
                        }
                    }
                }
                state.enabled = false;
            } else {
                const saved = { enabled: true };
                if (embed.thumbnail) next.thumbnail = { ...embed.thumbnail };
                if (!applyBranding(next, branding, saved)) return;
                rememberToggleState(action, saved);
            }
            embeds[Number(index)] = next;
            updateMessage(channelId, messageId, { embeds });
        });
    },

    stop() {
        active = false;
        removeMessageAccessory("Dearrow");
        cache.clear();
        inFlight.clear();
        pendingMessages.clear();
        toggledState.clear();
    },

    gateway: {
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            if (!settings.store.dearrowByDefault) return;
            for (const msg of MessageStore.getMessages(channelId)) {
                if (!Array.isArray(msg?.embeds)) continue;
                const cloned = msg.embeds.map((e: any) => ({
                    ...e,
                    thumbnail: e?.thumbnail ? { ...e.thumbnail } : e?.thumbnail,
                }));
                if (applyDearrow({ ...msg, channel_id: channelId, embeds: cloned })) {
                    updateMessage(channelId, msg.id, { embeds: cloned });
                }
            }
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (applyDearrow(data)) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (applyDearrow(data)) return data;
        },
    },
});
