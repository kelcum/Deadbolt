const { OptionType, definePlugin, definePluginSettings, dataStore, storage, ui, stores, messages, native } = equicord;

const API_BASE = "https://manti.vendicated.dev/api/reviewdb";
const BLOCKED_KEY = "ReviewDB_blockedUsers";
const TOKEN_KEY = "reviewdbToken";
const TOKENS_BY_USER_KEY = "reviewdbTokensByUser";
const WEBSITE = "https://reviewdb.mantikafasi.dev";
const AUTH_CALLBACK = `${API_BASE}/auth`;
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
    return stores.me()?.id ? String(stores.me()!.id) : "";
}

function getToken(): string {
    const uid = currentUserId();
    if (uid) {
        const byUser = storage.get<Record<string, string>>(TOKENS_BY_USER_KEY, {});
        if (byUser && typeof byUser[uid] === "string" && byUser[uid]) {
            return byUser[uid];
        }
    }
    return storage.get<string>(TOKEN_KEY, "");
}

function saveToken(token: string): void {
    const uid = currentUserId();
    if (uid) {
        const prev = storage.get<Record<string, string>>(TOKENS_BY_USER_KEY, {});
        const next: Record<string, string> = prev && typeof prev === "object" ? { ...prev } : {};
        next[uid] = token;
        storage.set(TOKENS_BY_USER_KEY, next);
    }
    storage.set(TOKEN_KEY, token);
}

function clearToken(): void {
    const uid = currentUserId();
    if (uid) {
        const prev = storage.get<Record<string, string>>(TOKENS_BY_USER_KEY, {});
        if (prev && typeof prev === "object" && uid in prev) {
            const next = { ...prev };
            delete next[uid];
            storage.set(TOKENS_BY_USER_KEY, next);
        }
    }
    storage.delete(TOKEN_KEY);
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

function authorize() {
    const authorizeUrl = new URL("https://discord.com/oauth2/authorize");
    authorizeUrl.searchParams.set("client_id", "915703782174752809");
    authorizeUrl.searchParams.set("redirect_uri", AUTH_CALLBACK);
    authorizeUrl.searchParams.set("response_type", "code");
    authorizeUrl.searchParams.set("scope", "identify");
    native.openExternal?.(authorizeUrl.href);
}

async function updateAuthorization(value: string) {
    try {
        const callback = new URL(value.trim());
        if (`${callback.origin}${callback.pathname}` !== AUTH_CALLBACK || !callback.searchParams.get("code")) {
            native.showToast?.("Paste the ReviewDB authorization callback URL.", "warning");
            return;
        }
        callback.searchParams.set("clientMod", "vencord");
        const response = await fetch(callback, { headers: { Accept: "application/json" } });
        const result = await response.json<{ token?: string; message?: string; }>();
        if (!response.ok || !result?.token) {
            throw new Error(result?.message || "Authorization failed");
        }
        saveToken(result.token);
        native.showToast?.("Successfully logged in to ReviewDB!", "success");
        void checkNewReviews();
    } catch (err) {
        native.showToast?.(
            err instanceof Error ? err.message : "Could not finish ReviewDB authorization.",
            "danger",
        );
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
        await dataStore.set(BLOCKED_KEY, profile.blockedUsers).catch(() => {});
    }

    const lastReviewId = profile.lastReviewID;
    if (settings.store.notifyReviews && typeof lastReviewId === "number") {
        const previous = storage.get<number>("lastReviewId", 0);
        if (previous && previous < lastReviewId && lastReviewId !== 0) {
            native.showToast?.("You have new reviews on your profile!");
        }
        storage.set("lastReviewId", lastReviewId);
    }

    const notif = profile.notification;
    if (notif) {
        if (notif.type === 1) {
            const appealUrl = `${WEBSITE}/api/redirect?${new URLSearchParams({ token, page: "dashboard/appeal" }).toString()}`;
            ui.modals.confirm({
                title: notif.title || "ReviewDB Notification",
                body: notif.content || "",
                confirmText: "Appeal",
                onConfirm: () => native.openExternal?.(appealUrl),
            });
        } else {
            ui.modals.alert(notif.title || "ReviewDB Notification", notif.content || "");
        }
        void reviewRequest(`/notifications?id=${encodeURIComponent(String(notif.id))}`, "PATCH").catch(() => {});
    }
}

async function showBlockedUsersModal() {
    if (!getToken()) {
        ui.modals.alert("ReviewDB", "Authorize with ReviewDB first to view and manage blocked users.");
        return;
    }
    try {
        const blocks = await reviewRequest<Array<{ discordID?: string; username?: string; }>>("/blocks", "GET");
        const list = Array.isArray(blocks) ? blocks : [];
        const body = list.length
            ? list.map(u => `• ${u.username || "Unknown"} (${u.discordID || "?"})`).join("\n")
                + "\n\nUse /unblockreview <userId> to unblock or /blockreview <userId> to block."
            : "No blocked users.\n\nUse /blockreview <userId> to block a user in ReviewDB.";
        ui.modals.alert("ReviewDB — Blocked Users", body);
    } catch (err) {
        ui.modals.alert("ReviewDB", err instanceof Error ? err.message : "Could not fetch blocked users.");
    }
}

const settings = definePluginSettings({
    authorize: {
        type: OptionType.COMPONENT,
        description: "Authorize with ReviewDB",
        render(): Equicord.UiNode {
            const signedIn = Boolean(getToken());
            return {
                type: "row",
                gap: 8,
                wrap: true,
                children: [
                    { type: "button", id: "rdb-auth", label: signedIn ? "Re-authorize ReviewDB" : "Authorize with ReviewDB", variant: "primary", action: "auth" },
                    { type: "button", id: "rdb-auth-finish", label: "Finish From Clipboard", variant: "secondary", action: "finalize" },
                    { type: "button", id: "rdb-sign-out", label: "Sign Out", variant: "danger_secondary", action: "sign-out", disabled: !signedIn },
                ],
            };
        },
        onAction(action: string) {
            if (action === "auth") authorize();
            if (action === "finalize") void updateAuthorization(native.readClipboard?.() ?? "");
            if (action === "sign-out") {
                clearToken();
                storage.delete("lastReviewId");
                native.showToast?.("Signed out of ReviewDB.", "info");
            }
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
                native.openExternal?.(url);
            } else if (action === "support") {
                native.openExternal?.("https://github.com/sponsors/mantikafasi");
            } else if (action === "support-server") {
                native.openExternal?.("https://discord.gg/eWPBSbvznt");
            } else if (action === "blocks") {
                void showBlockedUsersModal();
            }
        },
    },
});

const cleanups: (() => void)[] = [];
const reviewTargetCache = new Map<number, string>();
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
        const blocked = new Set(stores.blocked().map(r => String(r?.id)));
        const localBlocked = (await dataStore.get<string[]>(BLOCKED_KEY)) ?? [];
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
        ? stores.message(event.channelId, event.messageId)
        : undefined;
    const userId = event.userId
        || (msg?.author?.id ? String(msg.author.id) : "");
    if (!userId) {
        native.showToast?.("ReviewDB: no user selected.", "warning");
        return;
    }
    const user = stores.user(userId) ?? msg?.author;
    const displayName = String(user?.global_name || user?.username || userId);

    openReviews(userId, displayName);
}

function openReviews(targetId: string, displayName: string) {
    void fetchReviews(targetId, { limit: REVIEWS_PER_PAGE, fetchVotes: true })
        .then(({ reviews, reviewCount, hasOptedOut }) => {
            if (!running) return;
            if (hasOptedOut) {
                ui.modals.alert(`ReviewDB — ${displayName}`, "This user has opted out of ReviewDB.");
                return;
            }
            const token = getToken();
            const openUrl = token ? `${WEBSITE}/api/redirect?token=${encodeURIComponent(token)}` : WEBSITE;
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
                    children: [{ type: "text", text: "Looks like nobody reviewed this user yet. You could be the first!", size: 14, color: "muted" }],
                }];

            ui.modals.open({
                title: `${displayName}'s Reviews (${reviewCount})`,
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
                        {
                            type: "text",
                            text: `Commands: /postreview ${targetId} <comment> · /votereview <id> <up|down> · /deletereview ${targetId} <id>`,
                            size: 12,
                            color: "muted",
                        },
                    ],
                },
                footer: [
                    { id: "rdb-open-web", label: "Open ReviewDB", variant: "primary", action: "open-web" },
                    { id: "rdb-close", label: "Close", variant: "secondary", action: "__eq_close__" },
                ],
                onAction(action) {
                    if (action === "open-web") {
                        native.openExternal?.(openUrl);
                    }
                },
            });
        })
        .catch(err => {
            if (!running) return;
            ui.modals.alert(
                "ReviewDB",
                err instanceof Error ? err.message : `Could not load reviews for ${displayName}.`,
            );
        });
}

function openServerReviews(event: Equicord.UiClickEvent) {
    const guildId = event.guildId || (event.channelId && stores.channel(event.channelId)?.guild_id);
    if (!guildId) return;
    openReviews(guildId, stores.guild(guildId)?.name || guildId);
}

function confirmReview(title: string, body: string, action: () => Promise<{ message?: string; }>) {
    ui.modals.confirm({
        title,
        body,
        confirmText: title,
        async onConfirm() {
            try {
                const result = await action();
                native.showToast?.(result?.message || "ReviewDB request completed.", "success");
            } catch (error) {
                ui.modals.alert("ReviewDB", error instanceof Error ? error.message : "The request failed.");
            }
        },
    });
}

definePlugin({
    name: "ReviewDB",
    description: "Review other users (Adds a new settings to profiles)",
    tags: ["Friends", "Servers"],
    authors: [
        { name: "mantikafasi", id: "287555395151593473" },
        { name: "V", id: "343383572805058560" },
    ],
    settings,

    start() {
        running = true;
        cleanups.push(ui.profileSections.add("reviewdb-section", {
            icon: "icons/LinkExternalSmall.svg",
            label: "User Reviews",
            tooltip: "View ReviewDB user reviews",
            onClick: openUserReviews,
        }));
        for (const navId of ["user-context", "user-profile-actions", "user-profile-overflow-menu"] as const) {
            cleanups.push(ui.contextMenus.add(navId, {
                icon: "icons/LinkExternalSmall.svg",
                id: "vc-rdb-user-reviews",
                label: "View Reviews",
                onClick: openUserReviews,
            }));
        }
        for (const navId of ["guild-context", "guild-header-popout"] as const) {
            cleanups.push(ui.contextMenus.add(navId, {
                icon: "icons/LinkExternalSmall.svg",
                id: "vc-rdb-server-reviews",
                label: "View Reviews",
                onClick: openServerReviews,
            }));
        }
        startupTimer = setTimeout(() => {
            startupTimer = null;
            void checkNewReviews();
        }, 4000);
    },

    gateway: {
        READY: checkNewReviews,
    },

    stop() {
        running = false;
        if (startupTimer !== null) {
            clearTimeout(startupTimer);
            startupTimer = null;
        }
        reviewTargetCache.clear();
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "postreview",
            description: "Post a ReviewDB review for a user or server",
            usage: "/postreview <userId|guildId> <comment>",
            execute(ctx) {
                const target = ctx.args[0] ?? "";
                const targetId = target.replace(/[<@!>]/g, "");
                const comment = ctx.rawArgs.trim().slice(target.length).trim();
                if (!/^\d+$/.test(targetId) || !comment) {
                    return { reply: "Usage: /postreview <userId|guildId> <comment>" };
                }
                if (!getToken()) {
                    native.showToast?.("Please authorize to add a review.", "danger");
                    authorize();
                    return { cancel: true };
                }
                confirmReview("Post Review", `Post this review to ${targetId}?\n\n${comment}`, () =>
                    reviewRequest(`/users/${targetId}/reviews`, "PUT", { userid: targetId, comment }),
                );
                return { cancel: true };
            },
        },
        {
            name: "deletereview",
            description: "Delete a ReviewDB review by target user ID and review ID",
            usage: "/deletereview <userId> <reviewId> | /deletereview <reviewId>",
            execute(ctx) {
                let targetUserId = "";
                let reviewId = NaN;
                if (ctx.args.length >= 2) {
                    targetUserId = (ctx.args[0] || "").replace(/[<@!>]/g, "");
                    reviewId = Number(ctx.args[1]);
                    if (!/^\d+$/.test(targetUserId) || !Number.isSafeInteger(reviewId) || reviewId <= 0) {
                        return { reply: "Usage: /deletereview <userId> <reviewId>" };
                    }
                } else {
                    reviewId = Number(ctx.args[0]);
                    if (!Number.isSafeInteger(reviewId) || reviewId <= 0) {
                        return { reply: "Usage: /deletereview <userId> <reviewId>" };
                    }
                    targetUserId = reviewTargetCache.get(reviewId) ?? "";
                    if (!targetUserId) {
                        return { reply: "Usage: /deletereview <userId> <reviewId> (target user ID not cached — include <userId> or view their reviews first)." };
                    }
                }
                confirmReview("Delete Review", `Delete review #${reviewId} on ${targetUserId}?`, () =>
                    reviewRequest(`/users/${encodeURIComponent(targetUserId)}/reviews`, "DELETE", { reviewid: reviewId }),
                );
                return { cancel: true };
            },
        },
        {
            name: "votereview",
            description: "Upvote, downvote, or clear your vote on a ReviewDB review",
            usage: "/votereview <reviewId> <up|down|clear>",
            execute(ctx) {
                const id = Number(ctx.args[0]);
                const dir = (ctx.args[1] || "").toLowerCase();
                if (!Number.isSafeInteger(id) || id <= 0 || !["up", "down", "clear"].includes(dir)) {
                    return { reply: "Usage: /votereview <reviewId> <up|down|clear>" };
                }
                if (!getToken()) {
                    native.showToast?.("Please authorize to vote on reviews.", "danger");
                    authorize();
                    return { cancel: true };
                }
                const req = dir === "clear"
                    ? reviewRequest<{ message?: string; }>(`/reviews/${id}/vote`, "DELETE")
                    : reviewRequest<{ message?: string; }>(`/reviews/${id}/vote`, "POST", { isUpvote: dir === "up" });
                void req
                    .then(res => native.showToast?.(res?.message || `Updated vote on review #${id}.`, "success"))
                    .catch(err => native.showToast?.(err instanceof Error ? err.message : "Vote failed.", "danger"));
                return { cancel: true };
            },
        },
        {
            name: "blockreview",
            description: "Block a user in ReviewDB",
            usage: "/blockreview <userId>",
            execute(ctx) {
                const userId = (ctx.args[0] || "").replace(/\D/g, "");
                if (!userId) return { reply: "Usage: /blockreview <userId>" };
                void reviewRequest("/blocks", "PATCH", { action: "block", discordId: userId })
                    .then(async () => {
                        const prev = (await dataStore.get<string[]>(BLOCKED_KEY)) ?? [];
                        if (!prev.includes(userId)) await dataStore.set(BLOCKED_KEY, [...prev, userId]);
                        native.showToast?.(`Successfully blocked user ${userId}.`, "success");
                    })
                    .catch(err => native.showToast?.(err instanceof Error ? err.message : "Block failed.", "danger"));
                return { cancel: true };
            },
        },
        {
            name: "unblockreview",
            description: "Unblock a user in ReviewDB",
            usage: "/unblockreview <userId>",
            execute(ctx) {
                const userId = (ctx.args[0] || "").replace(/\D/g, "");
                if (!userId) return { reply: "Usage: /unblockreview <userId>" };
                void reviewRequest("/blocks", "PATCH", { action: "unblock", discordId: userId })
                    .then(async () => {
                        const prev = (await dataStore.get<string[]>(BLOCKED_KEY)) ?? [];
                        await dataStore.set(BLOCKED_KEY, prev.filter(id => id !== userId));
                        native.showToast?.(`Successfully unblocked user ${userId}.`, "success");
                    })
                    .catch(err => native.showToast?.(err instanceof Error ? err.message : "Unblock failed.", "danger"));
                return { cancel: true };
            },
        },
        {
            name: "reportreview",
            description: "Report a ReviewDB review by its displayed number",
            usage: "/reportreview <reviewId>",
            execute(ctx) {
                const id = Number(ctx.args[0]);
                if (!Number.isSafeInteger(id) || id <= 0) return { reply: "Usage: /reportreview <reviewId>" };
                confirmReview("Report Review", `Report review #${id}?`, () =>
                    reviewRequest("/reports", "PUT", { reviewid: id }),
                );
                return { cancel: true };
            },
        },
        {
            name: "reviews",
            description: "Fetch ReviewDB reviews for a user",
            usage: "/reviews [userId] [page]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const page = Math.max(1, Number.parseInt(ctx.args[1] || "1", 10) || 1);
                const pageSize = 5;
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /reviews <userId> [page]");
                    return { cancel: true };
                }
                void fetchReviews(userId, { offset: (page - 1) * pageSize, limit: pageSize, fetchVotes: true })
                    .then(({ reviews, hasOptedOut, hasNextPage }) => {
                        if (hasOptedOut) {
                            messages.sendBotMessage(ctx.channelId, `User ${userId} has opted out of ReviewDB.`);
                            return;
                        }
                        if (!reviews.length) {
                            messages.sendBotMessage(ctx.channelId, `No ReviewDB reviews found for ${userId} (page ${page}).`);
                            return;
                        }
                        const lines = reviews.slice(0, pageSize).map(r => {
                            const who = r?.sender?.username || "Anonymous";
                            const sysTag = r?.type === ReviewType.System ? " [System]" : "";
                            const idTag = r?.id ? ` [#${r.id}]` : "";
                            const voteMark = r?.userVote === true ? " ▲" : r?.userVote === false ? " ▼" : "";
                            const scoreTag = typeof r?.score === "number" ? ` [${r.score >= 0 ? "+" : ""}${r.score}${voteMark}]` : "";
                            return `• ${who}${sysTag}${idTag}${scoreTag}: ${r?.comment || ""}`;
                        });
                        if (hasNextPage) lines.push(`(Page ${page} — use /reviews ${userId} ${page + 1} for more)`);
                        messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                    })
                    .catch(err => {
                        messages.sendBotMessage(
                            ctx.channelId,
                            `ReviewDB: ${err instanceof Error ? err.message : `could not fetch reviews for ${userId}.`}`,
                        );
                    });
                return { cancel: true };
            },
        },
    ],
});
