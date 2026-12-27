import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { RestAPI } from "@api/RestAPI";
import { MessageStore, UserStore } from "@api/Stores";
import { getCachedUser } from "@api/Users";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const MENTION_RE = /<@!?(\d{17,20})>/g;
const userCache = new Map<string, Record<string, any>>();
const missingUsers = new Set<string>();
const MAX_LOOKUPS = 5;
const inFlight = new Set<string>();
const retryPending = new Set<string>();
const retryCounts = new Map<string, number>();
const waiters = new Map<string, Array<{ channelId: string; messageId: string }>>();
const retryTimers = new Set<number>();
const MAX_RETRIES = 3;
const sources = new Map<string, Map<string, string>>();
let generation = 0;

function reset() {
    generation++;
    for (const timer of retryTimers) clearTimeout(timer);
    retryTimers.clear();
    sources.clear();
    userCache.clear();
    missingUsers.clear();
    inFlight.clear();
    retryPending.clear();
    retryCounts.clear();
    waiters.clear();
}

function cacheUser(user: Record<string, any>): void {
    if (!user?.username || typeof user.id !== "string") return;
    missingUsers.delete(user.id);
    if (userCache.size >= 1000) {
        const oldest = userCache.keys().next().value;
        if (oldest !== undefined) userCache.delete(oldest);
    }
    userCache.set(user.id, user);
}

function resolveCachedUser(id: string): Record<string, any> | undefined {
    const cached = userCache.get(id);
    if (cached) return cached;
    const fromStore = UserStore.getUser(id);
    if (fromStore?.username) return fromStore;
    const nativeUser = getCachedUser(id);
    if (nativeUser?.username) {
        return {
            id: nativeUser.id,
            username: nativeUser.username,
            global_name: nativeUser.globalName,
            avatar: nativeUser.avatar,
        };
    }
    return undefined;
}

function addWaiter(userId: string, channelId?: string, messageId?: string): void {
    if (!channelId || !messageId) return;
    const list = waiters.get(userId) ?? [];
    if (!list.some(w => w.channelId === channelId && w.messageId === messageId)) {
        list.push({ channelId, messageId });
        waiters.set(userId, list);
    }
}

function fetchUser(id: string, channelId?: string, messageId?: string): void {
    if (!RestAPI || userCache.has(id) || missingUsers.has(id)) return;
    addWaiter(id, channelId, messageId);
    if (inFlight.has(id) || retryPending.has(id)) return;
    inFlight.add(id);
    const run = generation;
    RestAPI.get<Record<string, any>>({ url: `/users/${id}` })
        .then(res => {
            if (run !== generation) return;
            retryCounts.delete(id);
            if (res.body?.id === id && res.body.username) {
                cacheUser(res.body);
                const pending = waiters.get(id);
                if (pending) {
                    for (const w of pending) {
                        const existingMsg = MessageStore.getMessage(w.channelId, w.messageId);
                        if (!existingMsg?.content?.includes(`<@${id}>`) && !existingMsg?.content?.includes(`<@!${id}>`)) continue;
                        const existingMentions = Array.isArray(existingMsg?.mentions) ? [...existingMsg.mentions] : [];
                        const index = existingMentions.findIndex(u => u?.id === id);
                        if (index >= 0 && existingMentions[index].username) continue;
                        if (index >= 0) existingMentions[index] = res.body;
                        else existingMentions.push(res.body);
                        updateMessage(w.channelId, w.messageId, { mentions: existingMentions });
                    }
                }
            }
            waiters.delete(id);
        })
        .catch((err: any) => {
            if (run !== generation) return;
            if (err?.status === 429) {
                const attempts = (retryCounts.get(id) ?? 0) + 1;
                if (attempts <= MAX_RETRIES) {
                    retryCounts.set(id, attempts);
                    retryPending.add(id);
                    const delayMs = Math.max(300, Math.round(Number(err?.body?.retry_after ?? 1) * 1000));
                    const timer = setTimeout(() => {
                        retryTimers.delete(timer);
                        retryPending.delete(id);
                        if (run === generation) fetchUser(id);
                    }, delayMs);
                    retryTimers.add(timer);
                    return;
                }
            }
            if (err?.status === 404) {
                if (missingUsers.size >= 500) {
                    const oldest = missingUsers.values().next().value;
                    if (oldest !== undefined) missingUsers.delete(oldest);
                }
                missingUsers.add(id);
                for (const w of waiters.get(id) ?? []) refreshMessageAccessories(w.messageId);
            }
            retryCounts.delete(id);
            waiters.delete(id);
        })
        .finally(() => {
            if (run === generation) inFlight.delete(id);
        });
}

function hydrateMentions(msg: Record<string, any>, unresolved?: Set<string>): boolean {
    if (typeof msg?.content !== "string" || !msg.content.includes("<@")) return false;
    const existing = new Set<string>();
    if (Array.isArray(msg.mentions)) {
        for (const u of msg.mentions) {
            if (typeof u?.id === "string" && u.username) {
                existing.add(u.id);
                cacheUser(u);
            }
        }
    }
    let changed = false;
    MENTION_RE.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = MENTION_RE.exec(msg.content)) !== null) {
        const id = m[1];
        if (existing.has(id) || id === UserStore.getCurrentUser()?.id) continue;
        const cached = resolveCachedUser(id);
        if (cached) {
            if (!Array.isArray(msg.mentions)) msg.mentions = [];
            const index = msg.mentions.findIndex((u: any) => u?.id === id);
            if (index >= 0) msg.mentions[index] = cached;
            else msg.mentions.push(cached);
            existing.add(id);
            changed = true;
        } else if (unresolved) {
            if (!missingUsers.has(id)) unresolved.add(id);
        } else if (inFlight.size < MAX_LOOKUPS) {
            fetchUser(id, typeof msg.channel_id === "string" ? msg.channel_id : undefined, typeof msg.id === "string" ? msg.id : undefined);
        }
    }
    return changed;
}

function loadMention(id: string) {
    const messages = sources.get(id);
    if (!messages) return;
    const cached = resolveCachedUser(id);
    for (const [messageId, channelId] of messages) {
        if (cached) refreshMessageAccessories(messageId);
        else fetchUser(id, channelId, messageId);
    }
}

definePlugin({
    name: "ValidUser",
    description: "Resolves unknown mentions from cache or by hovering over the mention icon.",
    authors: [Devs.Ven, Devs.Dolfies],
    searchTerms: ["MentionCacheFix"],
    isVencord: true,
    tags: ["Chat", "Utility"],

    start() {
        addMessageAccessory("ValidUser", ({ message, channelId, messageId }) => {
            if (!message.content?.includes("<@")) return null;
            const copy = { ...message, mentions: Array.isArray(message.mentions) ? [...message.mentions] : [] };
            const unresolved = new Set<string>();
            if (hydrateMentions(copy, unresolved)) updateMessage(channelId, messageId, { mentions: copy.mentions });
            if (!unresolved.size) return null;
            const children: Equicord.UiNode[] = [];
            for (const id of unresolved) {
                const messages = sources.get(id) ?? new Map<string, string>();
                if (messages.size >= 100) messages.delete(messages.keys().next().value!);
                messages.set(messageId, channelId);
                if (sources.size >= 500) sources.delete(sources.keys().next().value!);
                sources.set(id, messages);
                children.push({
                    type: "row", action: id,
                    children: [{ type: "icon", icon: "icons/At.svg", size: 16, tooltip: "Load user " + id, hoverMessageId: id }],
                });
                if (children.length === 5) break;
            }
            return { type: "row", gap: 4, children };
        }, undefined, ({ action }) => {
            if (action) loadMention(action);
        });
    },

    stop() {
        removeMessageAccessory("ValidUser");
        reset();
    },

    gateway: {
        READY: reset,
        "equicord:mention-hover"({ userId }: { userId: string; }) { loadMention(userId); },
        USER_UPDATE(u: Record<string, any>) {
            if (u && typeof u.id === "string") cacheUser(u);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (msg?.author?.id) cacheUser(msg.author);
            if (hydrateMentions(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (hydrateMentions(msg)) return msg;
        },
    },
});
