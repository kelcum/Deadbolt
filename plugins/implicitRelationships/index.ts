import { openModal } from "@utils/modal";
import { sendGatewayPayload } from "@api/Gateway";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { GuildStore, RelationshipStore, UserStore } from "@api/Stores";
import { getCachedUser } from "@api/Users";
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
    other_user_id?: string;
    communication_rank?: number;
    communicationRank?: number;
}

let ranks: Map<string, number> | undefined;
let status = "";
let search = "";
let limit = 25;
let generation = 0;
let lookup: ReturnType<typeof setTimeout> | undefined;
const missing = new Set<string>();

function reset() {
    clearTimeout(lookup);
    lookup = undefined;
    missing.clear();
    generation++;
    ranks = undefined;
    status = search = "";
    limit = 25;
}

let panel: Equicord.CustomModalHandle | undefined;

function results(items: Affinity[]): Equicord.UiNode {
    const seen = new Set<string>();
    const rows = [];
    for (const item of items) {
        const id = item.user_id ?? item.other_user_id ?? item.otherUserId;
        if (!id || seen.has(id) || RelationshipStore.getRelationship(id)?.type) continue;
        const user = UserStore.getUser(id);
        if (!user?.username) continue;
        seen.add(id);
        const rank = item.communication_rank ?? item.communicationRank ?? Number.MAX_SAFE_INTEGER;
        rows.push({ id, name: user.global_name || user.username, username: user.username, rank });
    }
    rows.sort((a, b) => (settings.store.sortByAffinity ? a.rank - b.rank : 0) || a.name.localeCompare(b.name));
    if (!rows.length) return { type: "text", text: "No implicit relationships found among cached users.", color: "muted" };
    return {
        type: "scroll", id: "implicit-users", maxHeight: 400, gap: 6,
        children: rows.map(({ id, name, username }) => ({
            type: "row", gap: 8, children: [
                { type: "avatar", userId: id, name, size: 28 },
                { type: "text", text: name, weight: 600 },
                { type: "text", text: "@" + username, color: "muted" },
            ],
        })),
    };
}

async function showImplicit() {
    const account = UserStore.getCurrentUser()?.id;
    if (panel || !account) return;
    const modal = openModal({
        title: "Implicit Relationships",
        body: { type: "text", text: "Loading relationships…" },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    if (!modal.native) return;
    panel = modal;
    try {
        const response = await RestAPI.get<{ user_affinities?: Affinity[] }>({ url: "/users/@me/affinities/users" });
        if (panel !== modal) return;
        if (account !== UserStore.getCurrentUser()?.id) return modal.close();
        if (!response.ok || !Array.isArray(response.body?.user_affinities)) throw new Error("Affinities unavailable");
        modal.update({ body: results(response.body.user_affinities) });
    } catch {
        if (panel === modal) modal.update({ body: { type: "text", color: "danger", text: "Could not load relationships. Reopen to retry." } });
    }
}

definePlugin({
    name: "ImplicitRelationships",
    description: "Shows people you interact with who are outside your friends list.",
    tags: ["Friends", "Servers"],
    authors: [Devs.Dolfies],
    isVencord: true,
    settings,
    stop() {
        reset();
        panel?.close();
        panel = undefined;
    },
    gateway: {
        READY: reset,
        RELATIONSHIP_ADD: () => equicord.refreshSettingsTab(),
        RELATIONSHIP_REMOVE: () => equicord.refreshSettingsTab(),
        GUILD_MEMBERS_CHUNK({ members }) {
            if (!Array.isArray(members) || !missing.size) return;
            let changed = false;
            for (const member of members) {
                if (member?.user?.username && missing.delete(member.user.id)) changed = true;
            }
            if (changed) equicord.refreshSettingsTab();
        },
    },
    toolboxActions: {
        "Implicit Relationships": () => void showImplicit(),
        "Open Relationships Settings": () => equicord.openSettingsTab(),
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
            const heading = { type: "heading" as const, title: "Implicit Relationships" };
            const children: Equicord.UiNode[] = [
                heading,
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
                missing.clear();
                for (const [id, rank] of ranks) {
                    if (id === self || RelationshipStore.getRelationship(id)?.type) continue;
                    const user = UserStore.getUser(id);
                    const cached = user?.username ? undefined : getCachedUser(id);
                    const username = user?.username || cached?.username;
                    const name = user?.global_name || cached?.globalName || username || id;
                    if (!username && name === id) missing.add(id);
                    if (!`${name} ${username ?? ""} ${id}`.toLowerCase().includes(query)) continue;
                    users.push({ id, name, rank });
                }
                heading.title += ` (${users.length})`;
                if (missing.size && status) children.push({ type: "text", text: status, color: "muted" });
                if (missing.size) children.push({
                    type: "button", id: "load-names", label: lookup === undefined ? "Load Names" : "Loading Names...",
                    action: "load-names", disabled: lookup !== undefined,
                });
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
            else if (action === "load-names" && lookup === undefined && missing.size) {
                const guilds = GuildStore.getGuilds().map(g => g.id).filter(Boolean);
                const ids = [...missing];
                status = guilds.length ? "" : "No servers to search.";
                let offset = 0;
                function requestMembers() {
                    lookup = undefined;
                    while (guilds.length && missing.size) {
                        const guild_id = guilds[guilds.length - 1];
                        const user_ids = ids.slice(offset, offset + 100).filter(id => missing.has(id));
                        offset += 100;
                        if (offset >= ids.length) {
                            guilds.pop();
                            offset = 0;
                        }
                        if (!user_ids.length) continue;
                        try {
                            sendGatewayPayload(8, { guild_id, user_ids, presences: false });
                        } catch {
                            status = "Could not request members.";
                            break;
                        }
                        lookup = setTimeout(requestMembers, 1000);
                        break;
                    }
                    if (lookup === undefined) equicord.refreshSettingsTab();
                }
                requestMembers();
            } else if (action === "search") {
                search = value ?? "";
                limit = 25;
            } else if (action === "more") limit += 25;
            else if (ranks?.has(action)) openUserProfile?.(action);
        },
    },
});
