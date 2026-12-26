import { RestAPI } from "@api/RestAPI";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { loadTags, normalizeTag, STORE_KEY } from "./search";

let tagsMap: Record<string, string[]> = {};
let draftTag = "";
const draftUsersByTag: Record<string, string> = {};
const draftRenameByTag: Record<string, string> = {};
let started = false;
let generation = 0;
let search = "";
let picker: Equicord.CustomModalHandle | undefined;

function saveTags(): void {
    void DataStore.set(STORE_KEY, JSON.stringify(Object.entries(tagsMap).map(([tagName, userIds]) => ({ tagName, userIds }))));
}

function toggleUserInTag(tag: string, userId: string): boolean {
    if (!Object.hasOwn(tagsMap, tag)) return false;
    const members = new Set(tagsMap[tag]);
    const removing = members.has(userId);
    if (removing) members.delete(userId);
    else members.add(userId);
    tagsMap[tag] = [...members];
    saveTags();
    return !removing;
}

function matches(query: string) {
    const ids = new Set(query.split("&").slice(1).flatMap(part => tagsMap[normalizeTag(part)] ?? []));
    if (!ids.size) return [];
    const friends = new Set(RelationshipStore.getFriends().map(friend => friend.id));
    const channels = new Map<string, string>();
    for (const channel of ChannelStore.getChannels()) {
        if (channel.type !== 1) continue;
        const id = channel.recipients?.[0]?.id ?? channel.recipient_ids?.[0];
        if (ids.has(id)) channels.set(id, channel.id);
    }
    return [...ids].filter(id => friends.has(id) || channels.has(id)).map(id => {
        const user = UserStore.getUser(id);
        return { id, label: user?.global_name || user?.username || id, channel: channels.get(id) };
    }).sort((a, b) => a.label.localeCompare(b.label));
}

function results(query: string): Equicord.UiNode {
    const rows = matches(query);
    const hint = query ? "No matching friends or DMs"
        : Object.keys(tagsMap).map(tag => "&" + tag).join("  ") || "Add tags in FriendTags settings";
    return {
        type: "stack", gap: 6, children: [
            { type: "input", id: "tag-search", action: "find", placeholder: "Search by tag, e.g. &work &games", value: query },
            ...rows.map(({ id, label }) => ({
                type: "button" as const, label, id: "friend-" + id, action: "dm:" + id, tooltip: "Open DM",
            })),
            ...(!rows.length ? [{ type: "text" as const, text: hint }] : []),
        ],
    };
}

async function openResult(query: string, action: string) {
    const row = matches(query).find(user => action === "dm:" + user.id);
    if (!row || !started) return;
    const session = picker;
    const request = ++generation;
    try {
        const channel = row.channel ?? (await RestAPI.post<{ id: string }>({
            url: "/users/@me/channels", body: { recipient_id: row.id },
        })).body?.id;
        if (!started || request !== generation || session !== picker) return;
        if (!channel) throw new Error();
        session?.close();
        openChannel?.(channel);
    } catch {
        if (started && request === generation && session === picker) showToast?.("Could not open DM", "danger");
    }
}

const settings = definePluginSettings({
    findFriends: {
        type: OptionType.COMPONENT,
        description: "Open a conversation by tag",
        render: () => results(search),
        onAction(action: string, value?: string) {
            if (action !== "find") return void openResult(search, action);
            generation++;
            search = value ?? "";
        },
    },
    tagConfiguration: {
        type: OptionType.COMPONENT,
        description: "The tag configuration component",
        render(): Equicord.UiNode {
            const cards: Equicord.UiNode[] = Object.entries(tagsMap).map(([tag, ids]) => {
                const userButtons: Equicord.UiNode[] = ids.map(uid => {
                    const u = UserStore.getUser(uid);
                    const label = u?.global_name || u?.username || uid;
                    return {
                        type: "button",
                        id: `remove-user-${tag}-${uid}`,
                        label,
                        tooltip: `Remove ${label} from &${tag}`,
                        icon: "icons/XSmall.svg",
                        variant: "secondary",
                        size: "small",
                        action: `remove-user:${tag}:${uid}`,
                    };
                });
                return {
                    type: "card",
                    gap: 6,
                    bordered: true,
                    children: [
                        {
                            type: "row",
                            gap: 8,
                            justify: "between",
                            children: [
                                { type: "text", text: `&${tag} (${ids.length})`, weight: 600 },
                                {
                                    type: "button",
                                    id: `remove-${tag}`,
                                    label: "Remove",
                                    icon: "icons/Trash.svg",
                                    variant: "danger_secondary",
                                    size: "small",
                                    action: `remove:${tag}`,
                                },
                            ],
                        },
                        {
                            type: "row",
                            gap: 6,
                            children: [
                                {
                                    type: "input",
                                    id: `rename-input-${tag}`,
                                    value: draftRenameByTag[tag] ?? tag,
                                    placeholder: "Tag name",
                                    action: `draft-rename:${tag}`,
                                },
                                {
                                    type: "button",
                                    id: `rename-btn-${tag}`,
                                    label: "Rename",
                                    icon: "icons/Pencil.svg",
                                    variant: "secondary",
                                    size: "small",
                                    action: `rename:${tag}`,
                                },
                            ],
                        },
                        ...(userButtons.length
                            ? [{ type: "row" as const, gap: 6, wrap: true, children: userButtons }]
                            : [{ type: "text" as const, text: "No users tagged yet.", color: "muted" as const }]),
                        {
                            type: "row",
                            gap: 6,
                            children: [
                                {
                                    type: "input",
                                    id: `users-input-${tag}`,
                                    value: draftUsersByTag[tag] ?? "",
                                    placeholder: "User ID(s), comma-separated",
                                    action: `draft-users:${tag}`,
                                },
                                {
                                    type: "button",
                                    id: `add-users-${tag}`,
                                    label: "Add",
                                    icon: "icons/PlusSmall.svg",
                                    variant: "secondary",
                                    size: "small",
                                    action: `add-users:${tag}`,
                                },
                            ],
                        },
                    ],
                };
            });
            return {
                type: "stack",
                gap: 8,
                children: [
                    ...cards,
                    { type: "divider" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "input", id: "new-tag", value: draftTag, placeholder: "New tag name", action: "tag-name" },
                            { type: "button", id: "add-tag", label: "Add Tag", icon: "icons/PlusSmall.svg", variant: "primary", size: "small", action: "add" },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "tag-name") {
                draftTag = value ?? "";
            } else if (action === "add") {
                const tag = normalizeTag(draftTag);
                if (!tag || Object.hasOwn(tagsMap, tag)) return;
                tagsMap[tag] = [];
                draftTag = "";
                saveTags();
            } else if (action.startsWith("draft-rename:")) {
                const tag = action.slice("draft-rename:".length);
                draftRenameByTag[tag] = value ?? "";
            } else if (action.startsWith("rename:")) {
                const oldTag = action.slice("rename:".length);
                const newTag = normalizeTag(draftRenameByTag[oldTag] ?? "");
                if (!Object.hasOwn(tagsMap, oldTag) || !newTag || newTag === oldTag || Object.hasOwn(tagsMap, newTag)) return;
                tagsMap[newTag] = tagsMap[oldTag];
                delete tagsMap[oldTag];
                delete draftRenameByTag[oldTag];
                if (Object.hasOwn(draftUsersByTag, oldTag)) {
                    draftUsersByTag[newTag] = draftUsersByTag[oldTag];
                    delete draftUsersByTag[oldTag];
                }
                saveTags();
            } else if (action.startsWith("draft-users:")) {
                const tag = action.slice("draft-users:".length);
                draftUsersByTag[tag] = value ?? "";
            } else if (action.startsWith("add-users:")) {
                const tag = action.slice("add-users:".length);
                if (!Object.hasOwn(tagsMap, tag)) return;
                const raw = draftUsersByTag[tag] ?? "";
                const ids = raw.split(",").map(s => s.replace(/\D/g, "").trim()).filter(Boolean);
                if (!ids.length) return;
                const members = new Set(tagsMap[tag]);
                for (const id of ids) members.add(id);
                tagsMap[tag] = [...members];
                draftUsersByTag[tag] = "";
                saveTags();
            } else if (action.startsWith("remove-user:")) {
                const rest = action.slice("remove-user:".length);
                const sep = rest.indexOf(":");
                if (sep === -1) return;
                const tag = rest.slice(0, sep);
                const uid = rest.slice(sep + 1);
                if (!Object.hasOwn(tagsMap, tag)) return;
                tagsMap[tag] = tagsMap[tag].filter(id => id !== uid);
                saveTags();
            } else if (action.startsWith("remove:")) {
                const tag = action.slice(7);
                if (!Object.hasOwn(tagsMap, tag)) return;
                confirmAction({
                    title: "Remove Tag",
                    body: `Remove &${tag} from all friends?`,
                    confirmText: "Remove Tag",
                    onConfirm() {
                        delete tagsMap[tag];
                        delete draftUsersByTag[tag];
                        delete draftRenameByTag[tag];
                        saveTags();
                    },
                });
            }
        },
    },
});

definePlugin({
    name: "FriendTags",
    description: "Find friends and DMs by &tag in the toolbox or FriendTags settings.",
    tags: ["Shortcuts"],
    authors: [Devs.Samwich],
    settings,
    toolboxActions: {
        "Find Friends by Tag"() {
            if (picker) return;
            let query = "";
            picker = openModal({
                title: "Find Friends by Tag",
                body: results(query),
                onAction(action, value) {
                    if (action !== "find") return void openResult(query, action);
                    generation++;
                    query = value ?? "";
                    picker?.update({ body: results(query) });
                },
                onClose() { picker = undefined; },
            });
            if (!picker.native) picker = undefined;
        },
    },
    contextMenus: {
        "user-context": (children, { userId }) => {
            if (!userId) return;
            children.push({
                id: "vc-tag-group",
                label: "Tag",
                children: Object.keys(tagsMap).map(tag => ({
                    id: `vc-tag-${tag}`,
                    label: `${tagsMap[tag].includes(userId) ? "Remove from" : "Add to"} ${tag}`,
                    onClick: () => toggleUserInTag(tag, userId),
                })),
            });
        },
    },

    async start() {
        started = true;
        const tags = await loadTags();
        if (started) tagsMap = tags;
    },

    stop() {
        started = false;
        generation++;
        picker?.close();
        picker = undefined;
        tagsMap = {};
        search = "";
        draftTag = "";
        for (const k of Object.keys(draftUsersByTag)) delete draftUsersByTag[k];
        for (const k of Object.keys(draftRenameByTag)) delete draftRenameByTag[k];
    },
});
