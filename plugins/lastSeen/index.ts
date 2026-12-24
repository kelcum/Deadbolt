import * as DataStore from "@api/DataStore";
import { PresenceStore, RelationshipStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { fromNow } from "@utils/text";
import definePlugin from "@utils/types";

const STORE_KEY = "LastSeen_times";

let seen: Record<string, number> = {};
let dirty = false;
let timer: ReturnType<typeof setInterval> | undefined;
const online = new Set<string>();

const isFriend = (id: string) => RelationshipStore.getRelationship(id)?.type === 1;

function touch(id: string) {
    seen[id] = Date.now();
    dirty = true;
}

function update(id: string, isOnline: boolean) {
    if (isOnline || online.has(id)) touch(id);
    if (isOnline) online.add(id);
    else online.delete(id);
}

function save() {
    if (!dirty) return;
    dirty = false;
    DataStore.set(STORE_KEY, seen);
}

function sync() {
    for (const { id } of RelationshipStore.getFriends()) update(String(id), (PresenceStore.getPresence(String(id))?.status ?? "offline") !== "offline");
    save();
}

definePlugin({
    name: "LastSeen",
    description: "Shows on a friend's profile when they were last online, remembered on this device from what Discord shows while you are connected.",
    tags: ["Friends", "Utility"],
    authors: [DeadboltDevs.K3],

    renderProfileSection: {
        render({ userId }) {
            if (!isFriend(userId)) return null;
            const isOnline = (PresenceStore.getPresence(userId)?.status ?? "offline") !== "offline";
            if (!isOnline && !seen[userId]) return null;
            return {
                type: "stack",
                gap: 4,
                children: [
                    { type: "text", text: "Last Seen", size: 12, weight: 600 },
                    { type: "text", text: isOnline ? "Online now" : fromNow(seen[userId]), size: 14 },
                ],
            };
        },
        priority: 0,
    },

    gateway: {
        READY() {
            online.clear();
            sync();
        },
        PRESENCE_UPDATE({ user, status }: { user: { id: string; }; status: string; }) {
            if (isFriend(user.id)) update(user.id, status !== "offline");
        },
    },

    async start() {
        seen = (await DataStore.get<Record<string, number>>(STORE_KEY)) ?? {};
        sync();
        timer = setInterval(sync, 60_000);
    },

    stop() {
        clearInterval(timer);
        save();
        online.clear();
    },
});
