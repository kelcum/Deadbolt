import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "SortFriendRequests_receivedAt";

let running = false;
let receivedAt: Record<string, number> = {};

const settings = definePluginSettings({
    showDates: {
        type: OptionType.BOOLEAN,
        description: "Show dates on friend requests",
        default: false,
    },
});

function parseSince(since: unknown): number | null {
    if (typeof since === "number" && Number.isFinite(new Date(since).getTime())) return since;
    if (typeof since === "string" && since) {
        const ms = Date.parse(since);
        if (Number.isFinite(ms)) return ms;
    }
    return null;
}

function isPending(rel?: Record<string, any>) {
    const type = Number(rel?.type);
    return type === 3 || type === 4;
}

function requestTime(rel: Record<string, any>) {
    return parseSince(rel.since) ?? receivedAt[rel.id ?? rel.user_id] ?? 0;
}

function newestFirst(a: Record<string, any>, b: Record<string, any>) {
    return requestTime(b) - requestTime(a);
}

function requestLabel(rel: Record<string, any>) {
    const direction = Number(rel.type) === 3 ? "Incoming" : "Outgoing";
    const since = parseSince(rel.since);
    const time = requestTime(rel);
    if (!settings.store.showDates || !time || !Number.isFinite(new Date(time).getTime())) return direction;
    const date = new Date(time).toLocaleDateString();
    return since === null ? `${direction}, first seen ${date}` : `${direction}, ${date}`;
}

definePlugin({
    name: "SortFriends",
    description: "Sorts friend requests by date of receipt",
    tags: ["Friends", "Organisation"],
    authors: [Devs.Megu, EquicordDevs.CallMeGii],
    isVencord: true,
    isModified: true,
    settings,

    async start() {
        running = true;
        const saved = await DataStore.get<Record<string, number>>(STORE_KEY);
        if (running && saved && typeof saved === "object") {
            receivedAt = { ...saved, ...receivedAt };
        }
    },

    stop() {
        running = false;
        receivedAt = {};
    },

    settingsAboutComponent(): Equicord.UiNode {
        const requests = RelationshipStore.getPendingRequests().sort(newestFirst);
        const children: Equicord.UiNode[] = [{ type: "heading", title: `Pending requests (${requests.length})` }];
        for (const request of requests) {
            const id = request.id ?? request.user_id;
            const user = request.user ?? UserStore.getUser(id);
            children.push({
                type: "row", gap: 8, align: "center",
                children: [
                    { type: "text", text: user?.global_name || user?.username || id, weight: 600 },
                    { type: "text", text: requestLabel(request), color: "muted", size: 12 },
                ],
            });
        }
        return { type: "stack", gap: 6, children };
    },

    renderProfileSection: {
        includeModal: true,
        render({ userId }) {
            if (!settings.store.showDates) return null;
            const rel = RelationshipStore.getRelationship(userId);
            if (!rel || !isPending(rel) || !requestTime(rel)) return null;
            return { type: "text", text: "Friend request: " + requestLabel(rel), size: 12, color: "muted" };
        },
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.relationships)) return;
            const pending = data.relationships.filter(isPending);
            if (pending.length < 2) return;
            pending.sort(newestFirst);
            let next = 0;
            data.relationships = data.relationships.map(rel => isPending(rel) ? pending[next++] : rel);
            return data;
        },
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.relationships)) return;
            let dirty = false;
            const activePending = new Set<string>();
            for (const rel of data.relationships) {
                const id = String(rel?.id ?? rel?.user_id ?? "");
                if (!id) continue;
                const type = Number(rel?.type);
                if (type === 3 || type === 4) {
                    activePending.add(id);
                    const since = parseSince(rel?.since);
                    if (since && receivedAt[id] !== since) {
                        receivedAt[id] = since;
                        dirty = true;
                    } else if (!receivedAt[id]) {
                        receivedAt[id] = Date.now();
                        dirty = true;
                    }
                } else if (receivedAt[id]) {
                    delete receivedAt[id];
                    dirty = true;
                }
            }
            for (const id of Object.keys(receivedAt)) {
                if (!activePending.has(id)) {
                    delete receivedAt[id];
                    dirty = true;
                }
            }
            if (dirty) void DataStore.set(STORE_KEY, receivedAt);
        },
        RELATIONSHIP_ADD(data: Record<string, any>) {
            const id = String(data?.id ?? data?.user_id ?? "");
            if (!id) return;
            const type = Number(data?.type);
            if (type === 3 || type === 4) {
                const since = parseSince(data?.since);
                if (since) {
                    receivedAt[id] = since;
                    void DataStore.set(STORE_KEY, receivedAt);
                } else if (!receivedAt[id]) {
                    receivedAt[id] = Date.now();
                    void DataStore.set(STORE_KEY, receivedAt);
                }
            } else {
                if (receivedAt[id]) {
                    delete receivedAt[id];
                    void DataStore.set(STORE_KEY, receivedAt);
                }
            }
        },
        RELATIONSHIP_REMOVE(data: Record<string, any>) {
            const id = String(data?.id ?? data?.user_id ?? "");
            if (!id) return;
            if (receivedAt[id]) {
                delete receivedAt[id];
                void DataStore.set(STORE_KEY, receivedAt);
            }
        },
    },
});
