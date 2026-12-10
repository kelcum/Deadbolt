const { OptionType, definePlugin, definePluginSettings, storage, stores, styles, ui } = equicord;

const STREAKS_CSS = `
.vc-streaks-badge {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    margin-left: 4px;
    vertical-align: middle;
}
.vc-streaks-count {
    font-size: 12px;
    font-weight: 700;
    line-height: 1;
}
`;

interface StreakRecord {
    count: number;
    lastDay: string;
    activityDay?: string;
    selfSentToday: boolean;
    otherSentToday: boolean;
    username: string;
}

const STORAGE_KEY = "dmStreaks";
const AUTH_KEY = "localTrackingEnabled";
const MAX_DECORATIONS = 100;

const STREAK_THRESHOLDS = {
    ELITE: 100,
    DIAMOND: 60,
    PLATINUM: 45,
    GOLD: 30,
    SILVER: 14,
    BRONZE: 7,
} as const;

let selfId: string | null = null;
let disposeStyle: (() => void) | null = null;
const dmRecipients = new Map<string, string>(); // channelId -> other userId
const userNames = new Map<string, string>();
let removeMemberListSummary: (() => void) | null = null;
const messageDecorators = new Map<string, { targetUserId: string; dispose: () => void }>();

function dayKey(ts = Date.now()): string {
    const d = new Date(ts);
    try {
        const y = d.getFullYear();
        const m = String(d.getMonth() + 1).padStart(2, "0");
        const day = String(d.getDate()).padStart(2, "0");
        if (Number.isFinite(y)) return `${y}-${m}-${day}`;
    } catch {}
    return d.toISOString().slice(0, 10);
}

function prevDayKey(day: string): string {
    const d = new Date(`${day}T00:00:00Z`);
    d.setUTCDate(d.getUTCDate() - 1);
    return d.toISOString().slice(0, 10);
}

function isStreakValid(rec?: StreakRecord, today = dayKey()): boolean {
    if (!rec || rec.count < 1 || !rec.lastDay) return false;
    return rec.lastDay === today || rec.lastDay === prevDayKey(today);
}

function loadStreaks(): Record<string, StreakRecord> {
    const raw = storage.get<unknown>(STORAGE_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, StreakRecord>) : {};
}

function saveStreaks(map: Record<string, StreakRecord>): void {
    storage.set(STORAGE_KEY, map as unknown as Equicord.Json);
}

function colorFor(streak: number): string {
    if (streak >= STREAK_THRESHOLDS.ELITE) return settings.store.eliteColor;
    if (streak >= STREAK_THRESHOLDS.DIAMOND) return settings.store.diamondColor;
    if (streak >= STREAK_THRESHOLDS.PLATINUM) return settings.store.platinumColor;
    if (streak >= STREAK_THRESHOLDS.GOLD) return settings.store.goldColor;
    if (streak >= STREAK_THRESHOLDS.SILVER) return settings.store.silverColor;
    if (streak >= STREAK_THRESHOLDS.BRONZE) return settings.store.bronzeColor;
    return settings.store.defaultColor;
}

function isStreakActiveToday(rec: StreakRecord, today = dayKey()): boolean {
    return rec.lastDay === today || (rec.activityDay === today && rec.selfSentToday && rec.otherSentToday);
}

function syncMemberListSummary(map: Record<string, StreakRecord> = loadStreaks()) {
    const valid = Object.values(map)
        .filter(r => isStreakValid(r))
        .sort((a, b) => b.count - a.count);

    if (valid.length === 0) {
        removeMemberListSummary?.();
        removeMemberListSummary = null;
        return;
    }

    const top = valid[0];
    const meta = {
        header: true,
        icon: "icons/Fire.svg",
        label: `${valid.length} Streak${valid.length === 1 ? "" : "s"}`,
        tooltip: valid.slice(0, 5).map(r => `${r.username}: ${r.count}d`).join(" · "),
        color: isStreakActiveToday(top) ? colorFor(top.count) : "muted",
    };

    if (removeMemberListSummary) {
        ui.memberList.update("streaks-summary", meta);
    } else {
        removeMemberListSummary = ui.memberList.add("streaks-summary", {
            ...meta,
            onClick() {
                const current = Object.values(loadStreaks())
                    .filter(r => isStreakValid(r))
                    .sort((a, b) => b.count - a.count);
                ui.modals.alert(
                    `Active DM Streaks (${current.length})`,
                    current.length
                        ? current.map(r => `• ${r.username}: ${r.count} day${r.count === 1 ? "" : "s"}${isStreakActiveToday(r) ? " (active today)" : ""}`).join("\n")
                        : "No active DM streaks.",
                );
            },
        });
    }
}

function syncMessageDecorationsFor(userId?: string) {
    const map = loadStreaks();
    for (const [messageId, entry] of messageDecorators.entries()) {
        if (userId && entry.targetUserId !== userId) continue;
        const rec = map[entry.targetUserId];
        if (!isStreakValid(rec) || !rec) {
            entry.dispose();
            messageDecorators.delete(messageId);
            continue;
        }
        const active = isStreakActiveToday(rec);
        ui.messageDecorations.update(`streak-${messageId}`, {
            icon: "icons/Fire.svg",
            label: String(rec.count),
            tooltip: `${rec.count} day streak`,
            color: active ? colorFor(rec.count) : "muted",
        }, messageId);
    }
}

function syncAllMemberBadges() {
    const map = loadStreaks();
    syncMemberListSummary(map);
    syncMessageDecorationsFor();
}

function clearAllDecorations() {
    removeMemberListSummary?.();
    removeMemberListSummary = null;
    for (const entry of messageDecorators.values()) entry.dispose();
    messageDecorators.clear();
}

function attachMessageDecoration(messageId: string, targetUserId: string) {
    const rec = loadStreaks()[targetUserId];
    if (!isStreakValid(rec) || !rec) return;

    const prev = messageDecorators.get(messageId);
    if (prev) {
        prev.dispose();
        messageDecorators.delete(messageId);
    }
    while (messageDecorators.size >= MAX_DECORATIONS) {
        const oldest = messageDecorators.keys().next().value;
        if (!oldest) break;
        messageDecorators.get(oldest)?.dispose();
        messageDecorators.delete(oldest);
    }

    const active = isStreakActiveToday(rec);
    const dispose = ui.messageDecorations.add(`streak-${messageId}`, {
        icon: "icons/Fire.svg",
        label: String(rec.count),
        tooltip: `${rec.count} day streak`,
        color: active ? colorFor(rec.count) : "muted",
    }, messageId);
    messageDecorators.set(messageId, { targetUserId, dispose });
}

function hydrateDmChannel(ch: any) {
    if (ch?.type === 1 && typeof ch.id === "string" && Array.isArray(ch.recipients) && ch.recipients[0]?.id) {
        const other = ch.recipients[0];
        dmRecipients.set(ch.id, other.id);
        userNames.set(other.id, other.global_name || other.username || other.id);
    }
}

function resolveDmRecipient(channelId: string): string | undefined {
    const cached = dmRecipients.get(channelId);
    if (cached) return cached;
    const ch = stores.channel(channelId);
    if (ch) {
        hydrateDmChannel(ch);
        return dmRecipients.get(channelId);
    }
    return undefined;
}

function recordDmExchange(otherId: string, fromSelf: boolean, now = Date.now()): void {
    const today = dayKey(now);
    const yesterday = prevDayKey(today);
    const map = loadStreaks();
    const rec: StreakRecord = map[otherId] ?? {
        count: 0,
        lastDay: "",
        activityDay: today,
        selfSentToday: false,
        otherSentToday: false,
        username: userNames.get(otherId) ?? otherId,
    };

    if (rec.activityDay !== today) {
        rec.activityDay = today;
        rec.selfSentToday = false;
        rec.otherSentToday = false;
    }

    if (rec.lastDay && rec.lastDay !== today && rec.lastDay !== yesterday) {
        rec.count = 0;
    }

    if (fromSelf) rec.selfSentToday = true;
    else rec.otherSentToday = true;

    if (rec.selfSentToday && rec.otherSentToday && rec.lastDay !== today) {
        rec.count = rec.lastDay === yesterday ? rec.count + 1 : 1;
        rec.lastDay = today;
    }
    if (userNames.has(otherId)) rec.username = userNames.get(otherId)!;

    map[otherId] = rec;
    saveStreaks(map);
    syncMemberListSummary(map);
    syncMessageDecorationsFor(otherId);
}

const settings = definePluginSettings({
    account: {
        type: OptionType.COMPONENT,
        description: "Log in or out of the Streaks API.",
        render: (): Equicord.UiNode => {
            const active = storage.get<boolean>(AUTH_KEY, true);
            const entries = Object.entries(loadStreaks()).filter(([, r]) => isStreakValid(r));
            const children: Equicord.UiNode[] = [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        {
                            type: "button",
                            id: "streaks-toggle",
                            label: active ? "Pause Streak Tracking" : "Enable Streak Tracking",
                            icon: "icons/Fire.svg",
                            variant: active ? "danger_secondary" : "primary",
                            size: "small",
                            action: "toggle",
                        },
                        {
                            type: "button",
                            id: "streaks-clear",
                            label: "Clear Local Streaks",
                            variant: "secondary",
                            size: "small",
                            action: "clear",
                        },
                    ],
                },
            ];
            if (entries.length > 0) {
                children.push({
                    type: "text",
                    text: entries.map(([, r]) => `🔥 ${r.username}: ${r.count}d`).join(" · "),
                    size: 12,
                    color: "muted",
                });
            }
            return { type: "stack", gap: 6, children };
        },
        onAction: action => {
            if (action === "toggle") {
                storage.set(AUTH_KEY, !storage.get<boolean>(AUTH_KEY, true));
            } else if (action === "clear") {
                saveStreaks({});
                clearAllDecorations();
            }
        },
    },
    showOnSelf: {
        type: OptionType.BOOLEAN,
        description: "Show the streak on your own messages in DMs",
        default: false,
    },
    showOutsideDMs: {
        type: OptionType.BOOLEAN,
        description: "Show streaks on messages outside DMs",
        default: true,
    },
    eliteColor: {
        type: OptionType.STRING,
        description: "Elite Streak Color (100+ days)",
        default: "#9b39fe",
        onChange: syncAllMemberBadges,
    },
    diamondColor: {
        type: OptionType.STRING,
        description: "Diamond Streak Color (60+ days)",
        default: "#f7409c",
        onChange: syncAllMemberBadges,
    },
    platinumColor: {
        type: OptionType.STRING,
        description: "Platinum Streak Color (45+ days)",
        default: "#856bfe",
        onChange: syncAllMemberBadges,
    },
    goldColor: {
        type: OptionType.STRING,
        description: "Gold Streak Color (30+ days)",
        default: "#f75340",
        onChange: syncAllMemberBadges,
    },
    silverColor: {
        type: OptionType.STRING,
        description: "Silver Streak Color (14+ days)",
        default: "#f57b0b",
        onChange: syncAllMemberBadges,
    },
    bronzeColor: {
        type: OptionType.STRING,
        description: "Bronze Streak Color (7+ days)",
        default: "#b08d57",
        onChange: syncAllMemberBadges,
    },
    defaultColor: {
        type: OptionType.STRING,
        description: "Default Streak Color (1+ days)",
        default: "#f59e0b",
        onChange: syncAllMemberBadges,
    },
});

definePlugin({
    name: "Streaks",
    description: "Shows a streak next to a user when you exchange DMs with them on consecutive days.",
    authors: [
        { name: "Moowi", id: "246128594756173824" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Friends", "Fun"],
    settings,

    start() {
        disposeStyle = styles.register("streaks", STREAKS_CSS);
        selfId = stores.me()?.id ?? null;
        for (const ch of stores.channels()) hydrateDmChannel(ch);
        syncAllMemberBadges();
    },

    stop() {
        disposeStyle?.();
        disposeStyle = null;
        clearAllDecorations();
        selfId = null;
        dmRecipients.clear();
        userNames.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string }; private_channels?: any[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            dmRecipients.clear();
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) hydrateDmChannel(ch);
            }
            syncAllMemberBadges();
        },
        CHANNEL_CREATE(ch: any) {
            hydrateDmChannel(ch);
        },
        MESSAGE_CREATE(msg: { id?: string; channel_id?: string; author?: { id?: string; username?: string; global_name?: string; bot?: boolean }; timestamp?: string }) {
            if (!msg?.channel_id || !msg?.author?.id || msg.author.bot) return;
            const me = selfId ?? stores.me()?.id ?? null;
            if (!me) return;

            const otherId = resolveDmRecipient(msg.channel_id);
            const isDM = Boolean(otherId);

            if (isDM && otherId && storage.get<boolean>(AUTH_KEY, true)) {
                if (msg.author.id === otherId) {
                    userNames.set(otherId, msg.author.global_name || msg.author.username || otherId);
                }
                const ts = msg.timestamp ? Date.parse(msg.timestamp) : Date.now();
                recordDmExchange(otherId, msg.author.id === me, Number.isFinite(ts) ? ts : Date.now());
            }

            if (typeof msg.id === "string") {
                if (msg.author.id === me) {
                    if (settings.store.showOnSelf && isDM && otherId) {
                        attachMessageDecoration(msg.id, otherId);
                    }
                } else if (isDM || settings.store.showOutsideDMs) {
                    attachMessageDecoration(msg.id, msg.author.id);
                }
            }
        },
    },
});
