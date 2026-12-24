import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { RestAPI } from "@api/RestAPI";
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
    sender?: { username?: string; discordID?: string; profilePhoto?: string; badges?: ReviewBadge[]; };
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
        render(): Equicord.UiNode {
            return { type: "button", id: "rdb-auth", label: getToken() ? "Reauthorize" : "Authorize", action: "authorize" };
        },
        onAction() {
            confirmAction({
                title: "ReviewDB",
                body: "Allow ReviewDB to access your Discord username, avatar and banner?",
                confirmText: "Authorize",
                async onConfirm() {
                    const uid = currentUserId();
                    if (!uid || !running) return;
                    try {
                        const { body } = await RestAPI.post({
                            url: "/oauth2/authorize",
                            query: { client_id: "915703782174752809", response_type: "code", redirect_uri: API_BASE + "/auth", scope: "identify" },
                            body: { permissions: "0", authorize: true, integration_type: 0 },
                        });
                        const code = body?.location && new URL(body.location).searchParams.get("code");
                        if (!code) throw new Error();
                        const result = await fetch(API_BASE + "/auth?clientMod=vencord&code=" + encodeURIComponent(code), {
                            headers: { Accept: "application/json" },
                        });
                        if (!result.ok) throw new Error();
                        const { token } = await result.json<{ token?: string }>();
                        if (!token || uid !== currentUserId() || !running) throw new Error();
                        Storage.set(TOKENS_BY_USER_KEY, { ...Storage.get<Record<string, string>>(TOKENS_BY_USER_KEY, {}), [uid]: token });
                        showToast?.("ReviewDB authorized.", "success");
                    } catch {
                        showToast?.("Could not authorize ReviewDB.", "danger");
                    }
                },
            });
        },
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
    const viewer = currentUserId();
    let draft = "";
    let pickingEmoji = false;
    const emojis = ["😀", "😂", "🥹", "😍", "😭", "🤔", "👍", "❤️", "🔥", "🎉"];
    let busy = false;
    let closed = false;
    let modal: Equicord.CustomModalHandle | undefined;
    let data: Awaited<ReturnType<typeof fetchReviews>>;
    let offset = 0;

    function render() {
        const rows: Equicord.UiNode[] = [];
        const footer: Equicord.UiNode[] = [];
        for (const review of data.reviews) {
            const { sender, score = 0 } = review;
            const system = review.type === ReviewType.System;
            const name = sender?.username || "Anonymous";
            const own = !system && viewer && sender?.discordID === viewer;
            const meta: Equicord.UiNode[] = [{ type: "text", text: name, size: 12, color: "muted" }];
            if (system) meta.push({ type: "badge", text: "SYSTEM", color: "#ffffff", bg: "brand" });
            for (const badge of sender?.badges?.slice(0, 3) ?? []) {
                if (badge.icon?.startsWith("https://")) meta.push({ type: "image", src: badge.icon, size: 16, radius: 0 });
                else if (badge.name) meta.push({ type: "text", text: badge.name, size: 12, color: "muted" });
            }
            if (!system && !settings.store.hideTimestamps && review.timestamp) {
                meta.push({ type: "text", text: formatReviewDate(review.timestamp), size: 12, color: "muted" });
            }
            const children: Equicord.UiNode[] = [
                {
                    type: "avatar", userId: sender?.discordID, src: sender?.profilePhoto, size: 36,
                    name: system ? "✓" : name, fallbackColor: system ? "#146321" : undefined,
                },
                {
                    type: "stack", gap: 0, flexGrow: 1, minWidth: 0,
                    children: [
                        { type: "row", gap: 4, align: "center", wrap: true, children: meta },
                        { type: "text", text: review.comment || "", size: 13 },
                    ],
                },
            ];
            if (!system) {
                children.push(
                    { type: "text", text: String(score), weight: 600, size: 14, color: score > 0 ? "positive" : score < 0 ? "danger" : "muted" },
                    {
                        type: "stack", gap: 0, flexShrink: 0,
                        children: [true, false].map(up => ({
                            type: "row", action: (up ? "up:" : "down:") + review.id, radius: 4,
                            children: [{
                                type: "icon", icon: up ? "icons/ChevronSmallUp.svg" : "icons/ChevronSmallDown.svg",
                                size: 18, color: review.userVote === up ? up ? "positive" : "danger" : "muted",
                            }],
                        })),
                    },
                );
            }
            (own ? footer : rows).push({ type: "row", gap: 8, align: "center", paddingY: 8, flexShrink: 0, children });
        }
        if (data.hasNextPage) rows.push({ type: "button", id: "more", action: "more", label: "Load more", variant: "secondary" });
        if (!data.reviews.length) rows.push({ type: "text", text: "No reviews yet.", color: "muted" });
        const editing = footer.length > 0;
        const target = type === ReviewType.User ? "@" + displayName : displayName;
        if (pickingEmoji) footer.push({
            type: "row", gap: 6, wrap: true,
            children: emojis.map(emoji => ({
                type: "row", action: "emoji:" + emoji, padding: 4, radius: 4,
                children: [{ type: "text", text: emoji, size: 18 }],
            })),
        });
        footer.push({
            type: "row", gap: 8, align: "center",
            children: [
                {
                    type: "stack", flexGrow: 1, minWidth: 0,
                    children: [{ type: "input", id: "review", value: draft, action: "draft", placeholder: (editing ? "Update review for " : "Review ") + target }],
                },
                { type: "row", action: "emojis", children: [{ type: "icon", icon: "icons/ChatSmile.svg", size: 18, color: "muted" }] },
                { type: "button", id: "submit", label: editing ? "Update" : "Post", size: "small", action: "submit" },
            ],
        });
        const title = displayName + "'s Reviews (" + data.reviewCount + " Reviews)";
        const body: Equicord.UiNode = {
            type: "stack", width: 552, gap: 10, flexShrink: 1,
            children: [
                { type: "scroll", id: "rdb-reviews-scroll", height: 720, reservedHeight: (editing ? 270 : 210) + (pickingEmoji ? 48 : 0), gap: 2, children: rows },
                { type: "stack", borderTop: true, paddingY: 10, gap: 8, children: footer },
            ],
        };
        if (modal) modal.update({ title, body });
        else modal = openModal({ title, size: "lg", body, onAction, onClose() { closed = true; } });
    }

    async function onAction(action: string, value?: string) {
        if (!running || closed || viewer !== currentUserId()) return;
        if (action === "draft") {
            draft = value ?? "";
            return;
        }
        if (busy) return;
        busy = true;
        try {
            if (action === "emojis") {
                pickingEmoji = !pickingEmoji;
            } else if (action.startsWith("emoji:")) {
                const emoji = action.slice(6);
                if (!emojis.includes(emoji)) return;
                draft += emoji;
                pickingEmoji = false;
            } else if (action === "more") {
                const page = await fetchReviews(targetId, { limit: REVIEWS_PER_PAGE, offset: offset + REVIEWS_PER_PAGE, fetchVotes: true });
                data.reviews.push(...page.reviews.filter(r => r.type !== ReviewType.System));
                data.hasNextPage = page.hasNextPage;
                offset += REVIEWS_PER_PAGE;
            } else if (action === "submit") {
                const comment = draft.trim();
                if (!comment) return;
                await reviewRequest("/users/" + encodeURIComponent(targetId) + "/reviews", "PUT", { userid: targetId, comment });
                previews.delete(targetId);
                if (draft.trim() === comment) draft = "";
                data = await fetchReviews(targetId, { limit: REVIEWS_PER_PAGE, fetchVotes: true });
                offset = 0;
            } else {
                const [direction, id] = action.split(":");
                const review = data.reviews.find(r => r.id === Number(id));
                if (!review || !["up", "down"].includes(direction)) return;
                const isUpvote = direction === "up";
                const remove = review.userVote === isUpvote;
                await reviewRequest("/reviews/" + review.id + "/vote", remove ? "DELETE" : "POST", remove ? undefined : { isUpvote });
                const delta = review.userVote == null || remove ? 1 : 2;
                review.score = (review.score ?? 0) + (isUpvote !== remove ? delta : -delta);
                review.userVote = remove ? null : isUpvote;
            }
            if (running && !closed && viewer === currentUserId()) render();
        } catch (err) {
            showToast?.(err instanceof Error ? err.message : "Could not update reviews.", "danger");
        } finally {
            busy = false;
        }
    }

    void fetchReviews(targetId, { limit: REVIEWS_PER_PAGE, fetchVotes: true })
        .then(result => {
            if (!running || viewer !== currentUserId()) return;
            if (result.hasOptedOut) {
                showAlert(displayName + "'s Reviews", "This user has opted out of ReviewDB.");
                return;
            }
            data = result;
            render();
        })
        .catch(err => {
            if (running) showAlert("ReviewDB", err instanceof Error ? err.message : "Could not load reviews.");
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
            const visible = data?.reviews.filter(r => r.type !== ReviewType.System) ?? [];
            const node: Equicord.UiNode | null = !data || data.hasOptedOut || !visible.length ? null : {
                type: "profile_collection",
                label: "User Reviews",
                action: user.id,
                count: data.reviewCount,
                previews: visible.slice(0, 3).map(({ sender }) => {
                    const id = sender?.discordID;
                    const avatar = id && UserStore.getUser(id)?.avatar;
                    return {
                        userId: id,
                        src: sender?.profilePhoto?.startsWith("https://") ? sender.profilePhoto : avatar ? `https://cdn.discordapp.com/avatars/${id}/${avatar}.png?size=64` : undefined,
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
