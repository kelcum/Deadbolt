import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openUserProfile } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    sortByAffinity: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Whether to sort implicit relationships by their affinity to you.",
        onChange: () => equicord.refreshSettingsTab(),
    },
});

interface Affinity {
    user_id?: string;
    otherUserId?: string;
    communication_rank?: number;
    communicationRank?: number;
}

let ranks: Map<string, number> | undefined;
let status = "";
let search = "";
let limit = 25;
let generation = 0;

function reset() {
    generation++;
    ranks = undefined;
    status = search = "";
    limit = 25;
}

definePlugin({
    name: "ImplicitRelationships",
    description: "Shows people you interact with who are outside your friends list.",
    tags: ["Friends", "Servers"],
    authors: [Devs.Dolfies],
    isVencord: true,
    settings,
    stop: reset,
    gateway: {
        READY: reset,
        RELATIONSHIP_ADD: () => equicord.refreshSettingsTab(),
        RELATIONSHIP_REMOVE: () => equicord.refreshSettingsTab(),
    },
    toolboxActions: {
        "Implicit Relationships": () => equicord.openSettingsTab(),
    },
    settingsTab: {
        render() {
            if (!ranks && !status) {
                const request = generation;
                status = "Loading relationships...";
                RestAPI.get<{ user_affinities: Affinity[]; }>({ url: "/users/@me/affinities/users" }).then(({ body }) => {
                    if (request !== generation) return;
                    const users = new Map<string, number>();
                    for (const entry of body.user_affinities) {
                        const id = entry.user_id ?? entry.otherUserId;
                        if (id && /^\d+$/.test(id)) users.set(id, entry.communication_rank ?? entry.communicationRank ?? 0);
                    }
                    ranks = users;
                    status = "";
                }).catch(() => {
                    if (request === generation) status = "Could not load relationships.";
                }).finally(() => {
                    if (request === generation) equicord.refreshSettingsTab();
                });
            }
            const children: Equicord.UiNode[] = [
                { type: "heading", title: "Implicit Relationships" },
                { type: "row", gap: 8, children: [
                    { type: "input", id: "search", value: search, placeholder: "Search users", action: "search" },
                    { type: "button", id: "refresh", label: "Refresh", action: "refresh" },
                ] },
            ];
            if (!ranks) children.push({ type: "text", text: status, color: "muted" });
            else {
                const self = UserStore.getCurrentUser()?.id;
                const query = search.trim().toLowerCase();
                const users = [];
                for (const [id, rank] of ranks) {
                    if (id === self || RelationshipStore.getRelationship(id)?.type) continue;
                    const user = UserStore.getUser(id);
                    const name = user?.global_name || user?.username || id;
                    if (!`${name} ${user?.username ?? ""} ${id}`.toLowerCase().includes(query)) continue;
                    users.push({ id, name, rank });
                }
                const byRank = settings.store.sortByAffinity;
                users.sort((a, b) => (byRank ? a.rank - b.rank : 0) || a.name.localeCompare(b.name));
                for (const { id, name } of users.slice(0, limit)) {
                    children.push({
                        type: "row", gap: 8, align: "center", children: [
                            { type: "avatar", userId: id, name, size: 28 },
                            { type: "text", text: name, flexGrow: 1 },
                            { type: "button", id: "profile-" + id, label: "Show Profile", action: id, size: "small" },
                        ],
                    });
                }
                if (users.length > limit) children.push({ type: "button", id: "more", label: "Show More", action: "more" });
                if (!users.length) children.push({ type: "text", text: query ? "No matches" : "No implicit relationships", color: "muted" });
            }
            return { type: "stack", gap: 10, children };
        },
        onAction(action, value) {
            if (action === "refresh") reset();
            else if (action === "search") {
                search = value ?? "";
                limit = 25;
            } else if (action === "more") limit += 25;
            else if (ranks?.has(action)) openUserProfile?.(action);
        },
    },
});
