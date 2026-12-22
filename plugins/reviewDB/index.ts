import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import * as Storage from "@api/Storage";
import { ChannelStore, GuildStore, MessageStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { confirmAction, openModal, showAlert } from "@utils/modal";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const API_BASE = "https://manti.vendicated.dev/api/reviewdb";
const BLOCKED_KEY = "ReviewDB_blockedUsers";
const TOKEN_KEY = "reviewdbToken";
const TOKENS_BY_USER_KEY = "reviewdbTokensByUser";
const WEBSITE = "https://reviewdb.mantikafasi.dev";
const WARNING_FLAG = 0b00000010;
const REVIEWS_PER_PAGE = 50;

const enum ReviewType {
    User = 0,
    Server = 1,
    Support = 2,
    System = 3,
}

interface ReviewBadge {
    name?: string;
    description?: string;
    icon?: string;
    redirectURL?: string;
    type?: number;
}

interface Review {
    id: number;
    comment: string;
    timestamp: number;
    score?: number;
    star?: number;
    type?: number;
    userVote?: boolean | null;
    sender?: { username?: string; discordID?: string; badges?: ReviewBadge[]; };
}

interface UserReviewsResponse {
    message?: string;
    reviews?: Review[];
    hasNextPage?: boolean;
    reviewCount?: number;
    hasOptedOut?: boolean;
}

interface ReviewNotification {
    id: number;
    title: string;
    content: string;
    type: number;
}

interface CurrentUserResponse {
    lastReviewID?: number;
    blockedUsers?: string[];
    notification?: ReviewNotification | null;
}

let running = false;

function currentUserId(): string {
    return UserStore.getCurrentUser()?.id ? String(UserStore.getCurrentUser()!.id) : "";
}

function getToken(): string {
    const uid = currentUserId();
    if (uid) {
        const byUser = Storage.get<Record<string, string>>(TOKENS_BY_USER_KEY, {});
        if (byUser && typeof byUser[uid] === "string" && byUser[uid]) {
            return byUser[uid];
        }
    }
    return Storage.get<string>(TOKEN_KEY, "");
}

function formatReviewDate(tsSec: number): string {
    const d = new Date(tsSec * 1000);
    if (Number.isNaN(d.getTime())) return "";
    try {
        return d.toLocaleDateString();
    } catch {
        return d.toISOString().slice(0, 10);
    }
}

async function reviewRequest<T>(
    path: string,
    method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" = "GET",
    body?: Equicord.Json,
): Promise<T> {
    const token = getToken();
    if (!token) throw new Error("Authorize ReviewDB in the plugin settings first.");
    const headers: Record<string, string> = {
        Accept: "application/json",
        Authorization: token,
    };
    if (body !== undefined) headers["Content-Type"] = "application/json";
    const response = await fetch(`${API_BASE}${path}`, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
    });
    const result = await response.json<T & { message?: string; }>().catch(() => ({} as T & { message?: string; }));
    if (!response.ok) throw new Error(result?.message || `ReviewDB returned HTTP ${response.status}.`);
    return result;
}

async function checkNewReviews() {
    if (!running) return;
    const token = getToken();
    if (!token) return;
    const profile = await reviewRequest<CurrentUserResponse>("/users", "POST").catch(() => undefined);
    if (!running || !profile) return;

    if (Array.isArray(profile.blockedUsers)) {
        await DataStore.set(BLOCKED_KEY, profile.blockedUsers).catch(() => {});
    }

    const lastReviewId = profile.lastReviewID;
    if (settings.store.notifyReviews && typeof lastReviewId === "number") {
        const previous = Storage.get<number>("lastReviewId", 0);
        if (previous && previous < lastReviewId && lastReviewId !== 0) {
            showToast?.("You have new reviews on your profile!");
        }
        Storage.set("lastReviewId", lastReviewId);
    }

    const notif = profile.notification;
    if (notif) {
        if (notif.type === 1) {
            const appealUrl = `${WEBSITE}/api/redirect?${new URLSearchParams({ token, page: "dashboard/appeal" }).toString()}`;
            confirmAction({
                title: notif.title || "ReviewDB Notification",
                body: notif.content || "",
                confirmText: "Appeal",
                onConfirm: () => openExternal?.(appealUrl),
            });
        } else {
            showAlert(notif.title || "ReviewDB Notification", notif.content || "");
        }
        void reviewRequest(`/notifications?id=${encodeURIComponent(String(notif.id))}`, "PATCH").catch(() => {});
    }
}

async function showBlockedUsersModal() {
    if (!getToken()) {
        showAlert("ReviewDB", "Authorize with ReviewDB first to view and manage blocked users.");
        return;
    }
    try {
        const blocks = await reviewRequest<Array<{ discordID?: string; username?: string; }>>("/blocks", "GET");
        const list = Array.isArray(blocks) ? blocks : [];
        const body = list.length
            ? list.map(u => `• ${u.username || "Unknown"} (${u.discordID || "?"})`).join("\n")
            : "No blocked users.";
        showAlert("Blocked Users", body);
    } catch (err) {
        showAlert("ReviewDB", err instanceof Error ? err.message : "Could not fetch blocked users.");
    }
}

const settings = definePluginSettings({
    authorize: {
        type: OptionType.COMPONENT,
        render: () => null,
    },
    notifyReviews: {
        type: OptionType.BOOLEAN,
        description: "Notify about new reviews on startup",
        default: true,
    },
    showWarning: {
        type: OptionType.BOOLEAN,
        description: "Display warning to be respectful at the top of the reviews list",
        default: true,
    },
    hideTimestamps: {
        type: OptionType.BOOLEAN,
        description: "Hide timestamps on reviews",
        default: false,
    },
    hideBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Hide reviews from blocked users",
        default: true,
    },
    buttons: {
        type: OptionType.COMPONENT,
        description: "ReviewDB quick links",
        render(): Equicord.UiNode {
            return {
                type: "row",
                gap: 8,
                wrap: true,
                children: [
                    { type: "button", id: "rdb-blocks", label: "Manage Blocked Users", variant: "secondary", action: "blocks" },
                    { type: "button", id: "rdb-support", label: "Support ReviewDB development", variant: "positive", action: "support" },
                    { type: "button", id: "rdb-site", label: "ReviewDB website", variant: "secondary", action: "website" },
                    { type: "button", id: "rdb-support-server", label: "ReviewDB Support Server", variant: "secondary", action: "support-server" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "website") {
                const token = getToken();
                const url = token ? `${WEBSITE}/api/redirect?token=${encodeURIComponent(token)}` : WEBSITE;
                openExternal?.(url);
            } else if (action === "support") {
                openExternal?.("https://github.com/sponsors/mantikafasi");
            } else if (action === "support-server") {
                openExternal?.("https://discord.gg/eWPBSbvznt");
            } else if (action === "blocks") {
                void showBlockedUsersModal();
            }
        },
    },
});

const reviewTargetCache = new Map<number, string>();
const previews = new Map<string, { at: number; node: Equicord.UiNode | null }>();
let startupTimer: number | null = null;

async function fetchReviewVotes(userId: string): Promise<Map<number, boolean>> {
    const map = new Map<number, boolean>();
    if (!getToken()) return map;
    const data = await reviewRequest<{ votes?: Array<{ reviewID: number; isUpvote: boolean; }>; }>(
        `/users/${encodeURIComponent(userId)}/reviews/votes`,
        "GET",
    ).catch(() => undefined);
    for (const v of data?.votes ?? []) {
        if (typeof v?.reviewID === "number" && typeof v?.isUpvote === "boolean") {
            map.set(v.reviewID, v.isUpvote);
        }
    }
    return map;
}

async function fetchReviews(
    userId: string,
    opts: { offset?: number; limit?: number; fetchVotes?: boolean; } = {},
): Promise<{ reviews: Review[]; reviewCount: number; hasOptedOut: boolean; hasNextPage: boolean; }> {
    const url = new URL(`${API_BASE}/users/${encodeURIComponent(userId)}/reviews`);
    if (!settings.store.showWarning) url.searchParams.set("flags", String(WARNING_FLAG));
    if (opts.offset && opts.offset > 0) url.searchParams.set("offset", String(opts.offset));
    if (opts.limit && opts.limit > 0) url.searchParams.set("limit", String(opts.limit));

    const votesPromise = opts.fetchVotes ? fetchReviewVotes(userId) : Promise.resolve(new Map<number, boolean>());
    const res = await fetch(url);
    if (!res.ok) {
        const msg = res.status === 429
            ? "You are sending requests too fast. Wait a few seconds and try again."
            : `ReviewDB returned HTTP ${res.status}.`;
        throw new Error(msg);
    }
    const data = await res.json<UserReviewsResponse>();
    let list = Array.isArray(data?.reviews) ? data.reviews : [];
    if (settings.store.hideBlockedUsers) {
        const blocked = new Set(RelationshipStore.getBlocked().map(r => String(r?.id)));
        const localBlocked = (await DataStore.get<string[]>(BLOCKED_KEY)) ?? [];
        for (const id of localBlocked) blocked.add(String(id));
        list = list.filter(r => !blocked.has(String(r?.sender?.discordID ?? "")));
    }
    if (opts.fetchVotes && list.length > 0) {
        const voteMap = await votesPromise;
        if (voteMap.size > 0) {
            list = list.map(r => ({ ...r, userVote: voteMap.has(r.id) ? voteMap.get(r.id)! : null }));
        }
    }
    const systemReviews = list.filter(r => r.type === ReviewType.System);
    const normalReviews = list.filter(r => r.type !== ReviewType.System);
    list = [...systemReviews, ...normalReviews];
    for (const review of list) {
        if (typeof review?.id === "number" && review.id > 0) {
            if (reviewTargetCache.size >= 500) {
                const oldest = reviewTargetCache.keys().next().value;
                if (oldest !== undefined) reviewTargetCache.delete(oldest);
            }
            reviewTargetCache.set(review.id, userId);
        }
    }
    return {
        reviews: list,
        reviewCount: typeof data?.reviewCount === "number" ? data.reviewCount : list.length,
        hasOptedOut: Boolean(data?.hasOptedOut),
        hasNextPage: Boolean(data?.hasNextPage),
    };
}

function openUserReviews(event: Equicord.UiClickEvent) {
    const msg = event.channelId && event.messageId
        ? MessageStore.getMessage(event.channelId, event.messageId)
        : undefined;
    const userId = event.userId
        || (msg?.author?.id ? String(msg.author.id) : "");
    if (!userId) return;
    const user = UserStore.getUser(userId) ?? msg?.author;
    const displayName = String(user?.global_name || user?.username || userId);

    openReviews(userId, displayName, ReviewType.User);
}

function openReviews(targetId: string, displayName: string, type: ReviewType) {
    void fetchReviews(targetId, { limit: REVIEWS_PER_PAGE, fetchVotes: true })
        .then(({ reviews, reviewCount, hasOptedOut }) => {
            if (!running) return;
            if (hasOptedOut) {
                showAlert(`${displayName}'s Reviews`, "This user has opted out of ReviewDB.");
                return;
            }
            const rows: Equicord.UiNode[] = reviews.length
                ? reviews.map(review => {
                    const senderName = review.sender?.username || "Anonymous";
                    const senderId = review.sender?.discordID ? String(review.sender.discordID) : undefined;
                    const stamp = settings.store.hideTimestamps || !review.timestamp || review.type === ReviewType.System
                        ? ""
                        : formatReviewDate(review.timestamp);
                    const badgeNodes: Equicord.UiNode[] = [];
                    if (review.type === ReviewType.System) {
                        badgeNodes.push({ type: "badge", text: "System", color: "brand" });
                    }
                    if (Array.isArray(review.sender?.badges)) {
                        for (const b of review.sender!.badges.slice(0, 3)) {
                            if (b?.name) badgeNodes.push({ type: "badge", text: b.name, color: "muted" });
                        }
                    }
                    if (typeof review.score === "number") {
                        const voteMark = review.userVote === true ? " ▲" : review.userVote === false ? " ▼" : "";
                        badgeNodes.push({
                            type: "badge",
                            text: `${review.score >= 0 ? "+" : ""}${review.score}${voteMark}`,
                            color: review.score > 0 ? "positive" : review.score < 0 ? "danger" : "muted",
                        });
                    }
                    return {
                        type: "row",
                        align: "start",
                        gap: 10,
                        paddingX: 8,
                        paddingY: 8,
                        borderBottom: true,
                        children: [
                            { type: "avatar", userId: senderId, name: senderName, size: 36 },
                            {
                                type: "stack",
                                gap: 3,
                                flexGrow: 1,
                                children: [
                                    {
                                        type: "row",
                                        gap: 6,
                                        align: "center",
                                        wrap: true,
                                        children: [
                                            { type: "text", text: senderName, size: 14, weight: 600, color: "text" },
                                            ...badgeNodes,
                                            ...(stamp ? [{ type: "text", text: stamp, size: 12, color: "muted" } as Equicord.UiNode] : []),
                                        ],
                                    },
                                    { type: "text", text: review.comment || "", size: 14, color: "text" },
                                ],
                            },
                        ],
                    };
                })
                : [{
                    type: "stack",
                    align: "center",
                    paddingY: 32,
                    children: [{ type: "text", text: `Looks like nobody reviewed this ${type === ReviewType.User ? "user" : "server"} yet. You could be the first!`, size: 14, color: "muted" }],
                }];

            openModal({
                title: reviewCount ? `${displayName}'s Reviews (${reviewCount} Reviews)` : `${displayName}'s Reviews`,
                size: "lg",
                body: {
                    type: "stack",
                    gap: 10,
                    children: [
                        {
                            type: "scroll",
                            id: "rdb-reviews-scroll",
                            height: 340,
                            gap: 2,
                            children: rows,
                        },
                    ],
                },
                footer: [
                    { id: "rdb-close", label: "Close", variant: "secondary", action: "__eq_close__" },
                ],
            });
        })
        .catch(err => {
            if (!running) return;
            showAlert(
                "ReviewDB",
                err instanceof Error ? err.message : `Could not load reviews for ${displayName}.`,
            );
        });
}

function openServerReviews(event: Equicord.UiClickEvent) {
    const guildId = event.guildId || (event.channelId && ChannelStore.getChannel(event.channelId)?.guild_id);
    if (!guildId) return;
    openReviews(guildId, GuildStore.getGuild(guildId)?.name || guildId, ReviewType.Server);
}

const guildPopoutPatch: NavContextMenuPatchCallback = (children, { guildId }) => {
    if (!guildId) return;
    children.push({ id: "vc-rdb-server-reviews", label: "View Reviews", onClick: openServerReviews });
};

const userContextPatch: NavContextMenuPatchCallback = (children, { userId }) => {
    if (!userId) return;
    children.push({ id: "vc-rdb-user-reviews", label: "View Reviews", onClick: openUserReviews });
};

definePlugin({
    name: "ReviewDB",
    description: "Review other users (Adds a new settings to profiles)",
    tags: ["Friends", "Servers"],
    authors: [Devs.mantikafasi, Devs.Ven],
    isVencord: true,
    isModified: true,
    settings,

    contextMenus: {
        "guild-header-popout": guildPopoutPatch,
        "guild-context": guildPopoutPatch,
        "user-context": userContextPatch,
        "user-profile-actions": userContextPatch,
        "user-profile-overflow-menu": userContextPatch,
    },

    renderProfileCollection: {
        priority: 2,
        async render({ user }) {
            if (user.bot) return null;
            const cached = previews.get(user.id);
            if (cached && Date.now() - cached.at < 60_000) return cached.node;
            const data = await fetchReviews(user.id, { limit: 4 }).catch(() => undefined);
            if (!running) return null;
            const node: Equicord.UiNode | null = data?.hasOptedOut ? null : {
                type: "profile_collection",
                label: "User Reviews",
                action: user.id,
                count: data?.reviewCount ?? 0,
                previews: (data?.reviews ?? []).filter(r => r.type !== ReviewType.System).slice(0, 3).map(({ sender }) => {
                    const id = sender?.discordID;
                    const avatar = id && UserStore.getUser(id)?.avatar;
                    return {
                        userId: id,
                        src: avatar ? `https://cdn.discordapp.com/avatars/${id}/${avatar}.png?size=64` : undefined,
                        text: sender?.username?.slice(0, 1).toUpperCase() || "?",
                    };
                }),
            };
            if (previews.size >= 128) previews.delete(previews.keys().next().value!);
            previews.set(user.id, { at: Date.now(), node });
            return node;
        },
    },

    start() {
        running = true;
        startupTimer = setTimeout(() => {
            startupTimer = null;
            void checkNewReviews();
        }, 4000);
    },

    gateway: {
        READY: checkNewReviews,
        "equicord:extension-click"(event: Equicord.UiClickEvent) {
            if (event.slot === "profile_collection" && event.owner === "ReviewDB" && event.action) {
                openUserReviews({ ...event, userId: event.action });
            }
        },
    },

    stop() {
        running = false;
        if (startupTimer !== null) {
            clearTimeout(startupTimer);
            startupTimer = null;
        }
        reviewTargetCache.clear();
        previews.clear();
    },
});
