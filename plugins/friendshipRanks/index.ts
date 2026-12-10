const { OptionType, definePlugin, definePluginSettings, badges, stores, ui, messages, native } = equicord;

const settings = definePluginSettings({
    showFriendsInChat: {
        type: OptionType.BOOLEAN,
        description: "Show a friend icon on messages from friends.",
        default: false,
        onChange() {
            syncFriendBadges();
        },
    },
});

interface RankInfo {
    title: string;
    description: string;
    requirement: number;
    iconSrc: string;
}

const RANKS: RankInfo[] = [
    {
        title: "Sprout",
        description: "Your friendship is just starting",
        requirement: 0,
        iconSrc: "https://equicord.org/assets/plugins/friendshipRanks/sprout.png",
    },
    {
        title: "Blooming",
        description: "Your friendship is getting there! (1 Month)",
        requirement: 30,
        iconSrc: "https://equicord.org/assets/plugins/friendshipRanks/blooming.png",
    },
    {
        title: "Burning",
        description: "Your friendship has reached terminal velocity (3 Months)",
        requirement: 90,
        iconSrc: "https://equicord.org/assets/plugins/friendshipRanks/burning.png",
    },
    {
        title: "Fighter",
        description: "Your friendship is strong (6 Months)",
        requirement: 182.5,
        iconSrc: "https://equicord.org/assets/plugins/friendshipRanks/fighter.png",
    },
    {
        title: "Star",
        description: "Your friendship has been going on for a WHILE (1 Year)",
        requirement: 365,
        iconSrc: "https://equicord.org/assets/plugins/friendshipRanks/star.png",
    },
    {
        title: "Royal",
        description: "Your friendship has gone through thick and thin- a whole 2 years!",
        requirement: 730,
        iconSrc: "https://equicord.org/assets/plugins/friendshipRanks/royal.png",
    },
    {
        title: "Besties",
        description: "How do you even manage this??? (5 Years)",
        requirement: 1826.25,
        iconSrc: "https://equicord.org/assets/plugins/friendshipRanks/besties.png",
    },
];

function computeRank(sinceIso?: string): { rank: RankInfo; days: number; } {
    if (!sinceIso) return { rank: RANKS[0], days: 0 };
    const ts = Date.parse(sinceIso);
    if (!Number.isFinite(ts)) return { rank: RANKS[0], days: 0 };
    const days = Math.max(0, Math.floor((Date.now() - ts) / 86_400_000));
    let matched = RANKS[0];
    for (const rank of RANKS) {
        if (days >= rank.requirement) matched = rank;
    }
    return { rank: matched, days };
}

const cleanups: (() => void)[] = [];
let started = false;

function syncFriendBadges(): void {
    while (cleanups.length) cleanups.pop()?.();
    if (!started) return;
    for (const rel of stores.friends()) {
        if (!rel?.id) continue;
        const friendId = String(rel.id);
        const { rank, days } = computeRank(rel.since);
        cleanups.push(
            badges.add({
                id: `friendship-rank-${friendId}`,
                description: `${rank.title} — ${rank.description} (${days}d)`,
                iconSrc: rank.iconSrc,
                userIds: [friendId],
                position: badges.BadgePosition.END,
            }),
        );
        if (settings.store.showFriendsInChat) {
            cleanups.push(
                ui.messageDecorations.add(
                    `friendship-rank-icon-${friendId}`,
                    {
                        icon: "icons/Friends.svg",
                        label: rank.title,
                        tooltip: `Friend — ${rank.title} (${days}d)`,
                        iconOnly: true,
                        authorId: friendId,
                        onClick() {
                            const currentRel = stores.relationship(friendId);
                            const u = stores.user(friendId);
                            const name = u?.global_name || u?.username || friendId;
                            if (!currentRel || currentRel.type !== 1) {
                                native.showToast?.(`FriendshipRanks: ${name} is not in your friends list`, "info");
                                return;
                            }
                            const latest = computeRank(currentRel.since);
                            const sinceLine = currentRel.since
                                ? `\nFriends since: ${new Date(currentRel.since).toLocaleDateString()}`
                                : "";
                            ui.modals.alert(
                                latest.rank.title,
                                `${name}\n${latest.rank.description}\nDuration: ${latest.days} day(s)${sinceLine}`,
                            );
                        },
                    },
                    friendId,
                ),
            );
        }
    }
}

definePlugin({
    name: "FriendshipRanks",
    description: "Adds badges showcasing how long you have been friends with a user for",
    tags: ["Friends"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "luca.beyer", id: "405090676771127317" },
    ],
    settings,

    start() {
        started = true;
        syncFriendBadges();
    },

    stop() {
        started = false;
        while (cleanups.length) cleanups.pop()?.();
    },

    gateway: {
        READY() {
            syncFriendBadges();
        },
        RELATIONSHIP_ADD() {
            syncFriendBadges();
        },
        RELATIONSHIP_UPDATE() {
            syncFriendBadges();
        },
        RELATIONSHIP_REMOVE() {
            syncFriendBadges();
        },
    },

    commands: [
        {
            name: "friendrank",
            description: "Check your Friendship Rank with a friend",
            usage: "/friendrank <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /friendrank <userId>");
                    return { cancel: true };
                }
                const rel = stores.relationship(userId);
                if (!rel || rel.type !== 1) {
                    messages.sendBotMessage(ctx.channelId, `User ${userId} is not in your friends list.`);
                    return { cancel: true };
                }
                const { rank, days } = computeRank(rel.since);
                messages.sendBotMessage(ctx.channelId, `Friendship Rank with ${userId}: ${rank.title} — ${rank.description} (${days} days).`);
                return { cancel: true };
            },
        },
    ],
});
