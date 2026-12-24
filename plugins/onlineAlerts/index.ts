import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { PresenceStore, RelationshipStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openDm } from "@utils/discord";
import definePlugin, { OptionType } from "@utils/types";

interface PresenceUpdate {
    user: { id: string; };
    status: string;
    activities?: { type: number; name: string; }[];
}

interface Seen {
    online: boolean;
    games: string[];
}

const COOLDOWN = 5 * 60_000;

const settings = definePluginSettings({
    watchedUsers: {
        type: OptionType.STRING,
        description: "User IDs to watch, separated by commas. You can also right click someone to add them.",
        default: "",
    },
    allFriends: {
        type: OptionType.BOOLEAN,
        description: "Watch all your friends.",
        default: false,
    },
    onlineAlerts: {
        type: OptionType.BOOLEAN,
        description: "Alert when a watched person comes online.",
        default: true,
    },
    gameAlerts: {
        type: OptionType.BOOLEAN,
        description: "Alert when a watched person starts playing a game.",
        default: true,
    },
    games: {
        type: OptionType.STRING,
        description: "Only alert for these games, separated by commas. Leave empty for any game.",
        default: "",
    }
});

const seen = new Map<string, Seen>();
const lastAlert = new Map<string, number>();

const watchedIds = () => settings.store.watchedUsers.split(/[\s,]+/).filter(Boolean);

const isWatched = (id: string) => watchedIds().includes(id) || (settings.store.allFriends && RelationshipStore.getRelationship(id)?.type === 1);

const gamesOf = (activities: PresenceUpdate["activities"]) => (activities ?? []).filter(a => a.type === 0).map(a => a.name);

function alert(id: string, body: string) {
    const user = UserStore.getUser(id);
    if (!user) return;
    showNotification({
        title: user.global_name ?? user.username,
        body,
        icon: user.avatar ? `https://cdn.discordapp.com/avatars/${id}/${user.avatar}.png?size=128` : undefined,
        onClick: () => { openDm(id); },
    });
}

const userContext: Equicord.NavContextMenuPatchCallback = (children, { userId }) => {
    if (!userId || UserStore.getUser(userId)?.bot || userId === UserStore.getCurrentUser()?.id) return;
    const ids = watchedIds();
    const watched = ids.includes(userId);
    children.push({
        id: "vc-online-alerts-watch",
        label: "Online Alerts",
        checked: watched,
        onClick() {
            if (!watched) baseline(userId);
            settings.store.watchedUsers = (watched ? ids.filter(id => id !== userId) : [...ids, userId]).join(", ");
        },
    });
};

function baseline(id: string) {
    const presence = PresenceStore.getPresence(id);
    seen.set(id, { online: (presence?.status ?? "offline") !== "offline", games: gamesOf(presence?.activities) });
}

function remember() {
    for (const id of [...watchedIds(), ...(settings.store.allFriends ? RelationshipStore.getFriends().map(friend => String(friend.id)) : [])]) baseline(id);
}

function check({ user, status, activities }: PresenceUpdate) {
    if (!isWatched(user.id)) return;
    const now: Seen = { online: status !== "offline", games: gamesOf(activities) };
    const before = seen.get(user.id);
    seen.set(user.id, now);
    if (!before) return;

    if (settings.store.onlineAlerts && now.online && !before.online && Date.now() - (lastAlert.get(user.id) ?? 0) > COOLDOWN) {
        lastAlert.set(user.id, Date.now());
        alert(user.id, "Just came online.");
    }

    if (!settings.store.gameAlerts) return;
    const wanted = settings.store.games.split(",").map(g => g.trim().toLowerCase()).filter(Boolean);
    const started = now.games.find(g => !before.games.includes(g) && (!wanted.length || wanted.includes(g.toLowerCase())));
    if (started) alert(user.id, `Started playing ${started}.`);
}

definePlugin({
    name: "OnlineAlerts",
    description: "Notifies you when people you pick come online or start playing a game.",
    tags: ["Notifications", "Friends"],
    authors: [DeadboltDevs.K3],
    settings,
    contextMenus: {
        "user-context": userContext,
    },
    gateway: {
        PRESENCE_UPDATE: check,
        READY: remember,
        READY_SUPPLEMENTAL: remember,
    },
    start: remember,
    stop() {
        seen.clear();
        lastAlert.clear();
    }
});
