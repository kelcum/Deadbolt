import * as DataStore from "@api/DataStore";
import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { refreshMessageDecorations } from "@api/MessageDecorations";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { confirmAction } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const API_URL = "https://streaks.equicord.org/api";
const AUTHORIZE_URL = `${API_URL}/authorize`;
const CLIENT_ID = "1243063117852835941";
const AUTH_KEY = "vc-streaks-auth";

const STREAK_THRESHOLDS = {
    ELITE: 100,
    DIAMOND: 60,
    PLATINUM: 45,
    GOLD: 30,
    SILVER: 14,
    BRONZE: 7,
};

interface RemoteStreak {
    id: string;
    user_a_id: string;
    user_b_id: string;
    count: number;
    user_a_today: boolean;
    user_b_today: boolean;
    today_date: string | null;
    timezone_a?: string;
    timezone_b?: string;
    timezone_a_known?: boolean;
    timezone_b_known?: boolean;
    user_a_activity_date?: string | null;
    user_b_activity_date?: string | null;
    user_a_today_date?: string | null;
    user_b_today_date?: string | null;
}

const localTimezone = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";

let tokens: Record<string, string> = {};
let token: string | null = null;
let streaks: Record<string, RemoteStreak> = {};
let reauthorizing: Promise<boolean> | null = null;

function dateInTimezone(timezone: string, date = new Date()) {
    const parts = new Intl.DateTimeFormat("en-US", {
        timeZone: timezone,
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
    }).formatToParts(date);
    const part = (type: string) => parts.find(item => item.type === type)?.value ?? "";
    return `${part("year")}-${part("month")}-${part("day")}`;
}

function didUserSendToday(streak: RemoteStreak, isA: boolean) {
    const timezone = isA ? streak.timezone_a : streak.timezone_b;
    const activityDate = isA ? streak.user_a_activity_date : streak.user_b_activity_date;
    const flag = isA ? streak.user_a_today : streak.user_b_today;
    const reportedDate = isA ? streak.user_a_today_date : streak.user_b_today_date;
    const today = dateInTimezone(timezone || localTimezone);
    if (activityDate) return activityDate === today;
    return flag && (reportedDate || streak.today_date) === today;
}

function colorFor(count: number) {
    if (count >= STREAK_THRESHOLDS.ELITE) return settings.store.eliteColor;
    if (count >= STREAK_THRESHOLDS.DIAMOND) return settings.store.diamondColor;
    if (count >= STREAK_THRESHOLDS.PLATINUM) return settings.store.platinumColor;
    if (count >= STREAK_THRESHOLDS.GOLD) return settings.store.goldColor;
    if (count >= STREAK_THRESHOLDS.SILVER) return settings.store.silverColor;
    if (count >= STREAK_THRESHOLDS.BRONZE) return settings.store.bronzeColor;
    return settings.store.defaultColor;
}

function streakFor(userId: string) {
    const streak = streaks[userId];
    if (!streak || streak.count < 1) return null;
    const active = didUserSendToday(streak, true) && didUserSendToday(streak, false);
    return { count: streak.count, color: active ? colorFor(streak.count) : "#9ca3af" };
}

function dmRecipient(channel: Record<string, any> | undefined): string | undefined {
    const first = channel?.recipients?.[0] ?? channel?.recipient_ids?.[0];
    return typeof first === "string" ? first : first?.id;
}

function dmChannelFor(userId: string) {
    return ChannelStore.getChannels().find(c => c?.type === 1 && dmRecipient(c) === userId);
}

function setStreak(recipientId: string, streak: RemoteStreak) {
    streaks = { ...streaks, [recipientId]: streak };
    refreshMemberListDecorators(recipientId);
    refreshMessageDecorations(recipientId);
    if (settings.store.showOnSelf) refreshMessageDecorations(UserStore.getCurrentUser()?.id);
}

async function saveTokens() {
    await DataStore.set(AUTH_KEY, JSON.stringify({ state: { tokens }, version: 0 }));
}

async function loadTokens() {
    const raw = await DataStore.get<string>(AUTH_KEY);
    try {
        tokens = (raw && JSON.parse(raw)?.state?.tokens) || {};
    } catch {
        tokens = {};
    }
    token = tokens[UserStore.getCurrentUser()?.id ?? ""] ?? null;
}

async function setToken(next: string) {
    const id = UserStore.getCurrentUser()?.id;
    if (!id) return;
    token = next;
    tokens = { ...tokens, [id]: next };
    await saveTokens();
}

async function removeToken(id: string) {
    const next = { ...tokens };
    delete next[id];
    tokens = next;
    token = tokens[UserStore.getCurrentUser()?.id ?? ""] ?? null;
    await saveTokens();
}

async function expireToken(expired: string) {
    if (token !== expired) return;
    const id = UserStore.getCurrentUser()?.id;
    if (!id) return;
    await removeToken(id);
    streaks = {};
    refreshMemberListDecorators();
    refreshMessageDecorations();
    showToast?.("Streaks authorization expired. Reauthorize in the Streaks plugin settings.", "danger");
}

async function exchangeCode(): Promise<string | null> {
    const { body } = await RestAPI.post({
        url: "/oauth2/authorize",
        query: { client_id: CLIENT_ID, response_type: "code", redirect_uri: AUTHORIZE_URL, scope: "identify" },
        body: { permissions: "0", authorize: true, integration_type: 0 },
    });
    const code = body?.location && new URL(body.location).searchParams.get("code");
    if (!code) throw new Error("No code in redirect");
    const req = await fetch(`${AUTHORIZE_URL}?code=${encodeURIComponent(code)}`);
    if (!req.ok) throw new Error(`Request not OK: ${req.status}`);
    const { access_token } = await req.json();
    return access_token ?? null;
}

async function authorize() {
    try {
        const accessToken = await exchangeCode();
        if (accessToken) await setToken(accessToken);
        await migrate();
        await fetchStreaks();
    } catch (e) {
        showToast?.(`Failed to authorize: ${e instanceof Error ? e.message : String(e)}`, "danger");
        log.error("Failed to authorize", e);
    }
}

function reauthorize(current: string): Promise<boolean> {
    if (token !== current) return Promise.resolve(!!token);
    reauthorizing ??= (async () => {
        try {
            const { body: granted } = await RestAPI.get<any[]>({ url: "/oauth2/tokens", query: { application_ids: CLIENT_ID } });
            if (!granted?.some(t => t.application?.id === CLIENT_ID)) return false;
            const accessToken = await exchangeCode();
            if (!accessToken) return false;
            await setToken(accessToken);
            return true;
        } catch (e) {
            log.error("Failed to reauthorize", e);
            return false;
        } finally {
            reauthorizing = null;
        }
    })();
    return reauthorizing;
}

async function api(path: string, init: { method?: "POST"; body?: string; } = {}, retried = false): Promise<any> {
    const current = token;
    if (!current) return null;
    const res = await fetch(`${API_URL}${path}`, {
        method: init.method,
        headers: { Authorization: `Bearer ${current}`, ...(init.body ? { "Content-Type": "application/json" } : {}) },
        body: init.body,
    });
    if (res.status === 401) {
        if (!retried && await reauthorize(current)) return api(path, init, true);
        await expireToken(current);
        return null;
    }
    if (!res.ok) return null;
    const result = await res.json();
    return current === token ? result : null;
}

async function fetchStreaks() {
    try {
        const data: RemoteStreak[] | null = await api("/streaks");
        if (!data) return;
        const myId = UserStore.getCurrentUser()?.id;
        const map: Record<string, RemoteStreak> = {};
        for (const s of data) map[s.user_a_id === myId ? s.user_b_id : s.user_a_id] = s;
        streaks = map;
        refreshMemberListDecorators();
        refreshMessageDecorations();
    } catch (e) {
        log.error("Failed to fetch streaks", e);
    }
}

async function updateStreak(recipientId: string, senderId: string) {
    try {
        const streak = await api(`/streaks/${recipientId}`, {
            method: "POST",
            body: JSON.stringify({ sender_id: senderId, timezone: localTimezone }),
        });
        if (streak) setStreak(recipientId, streak);
    } catch (e) {
        log.error("Failed to update streak", e);
    }
}

async function refreshStreak(recipientId: string) {
    try {
        const streak = await api(`/streaks/${recipientId}`);
        if (streak) setStreak(recipientId, streak);
    } catch (e) {
        log.error("Failed to refresh streak", e);
    }
}

async function migrate() {
    const legacyData = await DataStore.get("vc-streaks-data");
    if (!token || !legacyData || Object.keys(legacyData).length === 0) return;
    try {
        if (await api("/streaks/migrate", { method: "POST", body: JSON.stringify(legacyData) }) !== null) {
            await DataStore.del("vc-streaks-data");
        }
    } catch (e) {
        log.error("Failed to migrate streaks", e);
    }
}

async function backfillRecentActivity() {
    const me = UserStore.getCurrentUser()?.id;
    if (!me) return;

    for (const streak of Object.values(streaks)) {
        const meIsA = streak.user_a_id === me;
        const recipientId = meIsA ? streak.user_b_id : streak.user_a_id;
        const channel = dmChannelFor(recipientId);
        if (!channel) continue;

        const timezoneA = streak.timezone_a || (meIsA ? localTimezone : streak.timezone_b) || localTimezone;
        const timezoneB = streak.timezone_b || (!meIsA ? localTimezone : streak.timezone_a) || localTimezone;
        const needsA = !streak.user_a_activity_date || streak.user_a_activity_date !== dateInTimezone(timezoneA);
        const needsB = !streak.user_b_activity_date || streak.user_b_activity_date !== dateInTimezone(timezoneB);
        if (!needsA && !needsB) continue;

        try {
            const { body: messages } = await RestAPI.get<any[]>({ url: `/channels/${channel.id}/messages`, query: { limit: 100 } });
            if (UserStore.getCurrentUser()?.id !== me) return;
            const todayActivity = new Set<string>();
            for (const message of messages ?? []) {
                const authorId = message.author?.id;
                if (authorId !== streak.user_a_id && authorId !== streak.user_b_id) continue;
                const sentAt = new Date(message.timestamp);
                if (Number.isNaN(sentAt.getTime())) continue;
                const authorTimezone = authorId === streak.user_a_id ? timezoneA : timezoneB;
                if (dateInTimezone(authorTimezone, sentAt) === dateInTimezone(authorTimezone)) todayActivity.add(authorId);
            }

            const sentA = needsA && todayActivity.has(streak.user_a_id);
            const sentB = needsB && todayActivity.has(streak.user_b_id);
            if (sentA) await updateStreak(recipientId, streak.user_a_id);
            if (sentB) await updateStreak(recipientId, streak.user_b_id);
            if (sentA || sentB) await refreshStreak(recipientId);
        } catch (error) {
            log.error("Failed to sync recent streak messages", error);
        }
    }
}

const settings = definePluginSettings({
    account: {
        type: OptionType.COMPONENT,
        description: "Log in or out of the Streaks API.",
        render(): Equicord.UiNode {
            return token
                ? { type: "button", id: "logout", label: "Log Out of Streaks API", variant: "danger", action: "logout" }
                : { type: "button", id: "login", label: "Log In to Streaks API", variant: "primary", action: "login" };
        },
        onAction(action: string) {
            if (action === "logout") {
                const id = UserStore.getCurrentUser()?.id;
                if (id) void removeToken(id);
            } else if (action === "login") {
                confirmAction({
                    title: "Streaks",
                    body: "Streaks will be able to access your username, avatar and banner.",
                    confirmText: "Authorize",
                    onConfirm: () => void authorize(),
                });
            }
        },
    },
    showOnSelf: {
        type: OptionType.BOOLEAN,
        description: "Show the streak on your own messages in DMs",
        default: false,
        onChange: () => refreshMessageDecorations(),
    },
    showOutsideDMs: {
        type: OptionType.BOOLEAN,
        description: "Show streaks on messages outside DMs",
        default: true,
        onChange: () => refreshMessageDecorations(),
    },
    eliteColor: {
        type: OptionType.STRING,
        description: "Elite Streak Color (100+ days)",
        default: "#9b39fe",
    },
    diamondColor: {
        type: OptionType.STRING,
        description: "Diamond Streak Color (60+ days)",
        default: "#f7409c",
    },
    platinumColor: {
        type: OptionType.STRING,
        description: "Platinum Streak Color (45+ days)",
        default: "#856bfe",
    },
    goldColor: {
        type: OptionType.STRING,
        description: "Gold Streak Color (30+ days)",
        default: "#f75340",
    },
    silverColor: {
        type: OptionType.STRING,
        description: "Silver Streak Color (14+ days)",
        default: "#f57b0b",
    },
    bronzeColor: {
        type: OptionType.STRING,
        description: "Bronze Streak Color (7+ days)",
        default: "#b08d57",
    },
    defaultColor: {
        type: OptionType.STRING,
        description: "Default Streak Color (1+ days)",
        default: "#f59e0b",
    },
});

definePlugin({
    name: "Streaks",
    description: "Shows a streak next to a user when you exchange DMs with them on consecutive days.",
    authors: [EquicordDevs.Moowi, Devs.thororen],
    tags: ["Friends", "Fun"],
    settings,

    async start() {
        await loadTokens();
        if (!token) return;
        await migrate();
        await fetchStreaks();
        await backfillRecentActivity();
    },

    stop() {
        token = null;
        streaks = {};
    },

    gateway: {
        async READY() {
            token = null;
            streaks = {};
            refreshMemberListDecorators();
            refreshMessageDecorations();
            await loadTokens();
            if (!token) return;
            await migrate();
            await fetchStreaks();
            await backfillRecentActivity();
        },
        MESSAGE_CREATE(message: Record<string, any>) {
            if (message.author?.bot || !token) return;

            const channel = ChannelStore.getChannel(message.channel_id);
            if (channel?.type !== 1) return;

            const recipientId = dmRecipient(channel);
            if (!recipientId) return;

            const me = UserStore.getCurrentUser()?.id;
            const cached = streaks[recipientId];
            const myIsA = cached?.user_a_id === me;
            const myFlag = cached && didUserSendToday(cached, myIsA);
            const theirFlag = cached && didUserSendToday(cached, !myIsA);
            const cachedMyTimezone = cached && (myIsA ? cached.timezone_a : cached.timezone_b);
            const timezoneReported = cached && (myIsA ? cached.timezone_a_known : cached.timezone_b_known);
            const needsTimezoneReport = !timezoneReported || !cachedMyTimezone || cachedMyTimezone !== localTimezone;

            if (myFlag && theirFlag && !needsTimezoneReport) return;

            if (message.author?.id === me && (!myFlag || needsTimezoneReport)) {
                void updateStreak(recipientId, message.author.id);
            } else if (message.author?.id === recipientId && (!theirFlag || needsTimezoneReport)) {
                void updateStreak(recipientId, message.author.id);
            }
        },
    },

    renderMessageDecoration({ message, channel }) {
        const userId = message.author?.id;
        if (!userId) return null;

        const isDM = channel?.type === 1;
        const target = userId === UserStore.getCurrentUser()?.id
            ? settings.store.showOnSelf && isDM ? dmRecipient(channel) : undefined
            : !isDM && !settings.store.showOutsideDMs ? undefined : userId;
        const streak = target && streakFor(target);
        if (!streak) return null;

        return {
            type: "row",
            gap: 2,
            align: "center",
            tooltip: `${streak.count} day streak`,
            children: [
                { type: "icon", icon: "icons/Fire.svg", size: 16, color: streak.color, tooltip: `${streak.count} day streak` },
                { type: "text", text: String(streak.count), size: 12, weight: 600, color: streak.color },
            ],
        };
    },

    renderMemberListDecorator({ user, type }) {
        if (type !== "dm" || !user?.id || user.id === UserStore.getCurrentUser()?.id) return null;
        const streak = streakFor(user.id);
        if (!streak) return null;
        return { icon: "icons/Fire.svg", text: String(streak.count), color: streak.color, tooltip: `${streak.count} day streak` };
    },
});
