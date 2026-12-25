import * as DataStore from "@api/DataStore";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { openChannel, openUserProfile, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "vc-friendtags-tags";
let tagsMap: Record<string, string[]> = {};
let draftTag = "";
const draftUsersByTag: Record<string, string> = {};
const draftRenameByTag: Record<string, string> = {};
let started = false;

function normalizeTag(raw: string): string {
    const tag = raw.trim().replace(/^&/, "").replace(/\s+/g, " ").trim().toLowerCase();
    if (!tag || tag.length > 32 || tag.includes("&") || tag.includes(":")) return "";
    if (Object.hasOwn(Object.prototype, tag) || tag === "__proto__" || tag === "constructor" || tag === "prototype") return "";
    return tag;
}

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

const settings = definePluginSettings({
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

function parseUserTags(text: string): string[] {
    const trimmed = text.trim();
    if (!trimmed) return [];
    const matches = trimmed.match(/&([^&]+)/g);
    if (matches) {
        return matches.map(m => m.slice(1).trim().toLowerCase()).filter(Boolean);
    }
    return [trimmed.toLowerCase()];
}

function queryTaggedUsers(query: string): { userId: string; label: string; tags: string[]; }[] {
    const requested = parseUserTags(query);
    const matchingTags = Object.entries(tagsMap).filter(([tag, ids]) => {
        if (!ids.length) return false;
        if (!requested.length) return true;
        return requested.some(q => tag === q || tag.includes(q));
    });
    const byUser = new Map<string, string[]>();
    for (const [tag, ids] of matchingTags) {
        for (const uid of ids) {
            const list = byUser.get(uid) ?? [];
            list.push(tag);
            byUser.set(uid, list);
        }
    }
    return [...byUser.entries()]
        .map(([userId, tags]) => {
            const u = UserStore.getUser(userId);
            return { userId, label: String(u?.global_name || u?.username || userId), tags };
        })
        .sort((a, b) => a.label.localeCompare(b.label));
}

async function openDmForUser(userId: string): Promise<void> {
    const existing = ChannelStore.getChannels().find((ch: any) =>
        ch?.type === 1 && Array.isArray(ch.recipients)
        && ch.recipients.some((r: any) => String(r?.id ?? r) === userId),
    );
    if (existing?.id) {
        openChannel?.(String(existing.id), null);
        return;
    }
    try {
        const res = await RestAPI.post<{ id?: string; }>({
            url: "/users/@me/channels",
            body: { recipient_id: userId },
        });
        if (res.body?.id) openChannel?.(String(res.body.id), null);
        else showToast?.("Could not open DM channel.", "warning");
    } catch {
        showToast?.("Could not open DM channel.", "danger");
    }
}

function openTagSwitcher(): void {
    let query = "&";
    const buildBody = (): Equicord.UiNode => {
        const tagNames = Object.keys(tagsMap).sort();
        const chips: Equicord.UiNode[] = tagNames.map(tag => ({
            type: "button",
            id: `ft-chip-${tag}`,
            label: `&${tag} (${tagsMap[tag].length})`,
            variant: "secondary",
            size: "small",
            action: `chip:${tag}`,
        }));
        const results = queryTaggedUsers(query === "&" ? "" : query);
        const rows: Equicord.UiNode[] = results.length
            ? results.map(item => ({
                type: "row",
                gap: 8,
                justify: "between",
                align: "center",
                children: [
                    {
                        type: "row",
                        gap: 8,
                        align: "center",
                        flexGrow: 1,
                        children: [
                            { type: "avatar", userId: item.userId, name: item.label, size: 24 },
                            {
                                type: "stack",
                                gap: 2,
                                flexGrow: 1,
                                children: [
                                    { type: "text", text: item.label, weight: 600 },
                                    { type: "text", text: item.tags.map(t => `&${t}`).join(" · "), size: 12, color: "muted" },
                                ],
                            },
                        ],
                    },
                    { type: "button", id: `ft-dm-${item.userId}`, label: "Open DM", variant: "primary", size: "small", action: `dm:${item.userId}` },
                    { type: "button", id: `ft-prof-${item.userId}`, label: "Profile", variant: "secondary", size: "small", action: `profile:${item.userId}` },
                ],
            }))
            : [{
                type: "text",
                text: tagNames.length ? "No tagged friends match that query." : "Create tags in FriendTags settings or from a user's context menu.",
                color: "muted",
            }];

        return {
            type: "stack",
            gap: 8,
            children: [
                { type: "input", id: "ft-query", value: query, placeholder: "Search with &tag...", action: "query" },
                ...(chips.length ? [{ type: "row" as const, gap: 6, wrap: true, children: chips }] : []),
                { type: "scroll", maxHeight: 320, gap: 6, children: rows },
            ],
        };
    };

    const modal = openModal({
        title: "Friend Tags Switcher",
        size: "md",
        body: buildBody(),
        onAction(action, value) {
            if (action === "query") {
                query = value ?? "";
                modal.update({ body: buildBody() });
            } else if (action.startsWith("chip:")) {
                query = `&${action.slice(5)}`;
                modal.update({ body: buildBody() });
            } else if (action.startsWith("dm:")) {
                const uid = action.slice(3);
                modal.close();
                void openDmForUser(uid);
            } else if (action.startsWith("profile:")) {
                const uid = action.slice(8);
                modal.close();
                openUserProfile?.(uid);
            }
        },
    });
}

definePlugin({
    name: "FriendTags",
    description: "Allows you to filter by custom tags in the quick switcher by starting a search with &",
    tags: ["Shortcuts"],
    authors: [Devs.Samwich],
    settings,
    toolboxActions: {
        "Search Friend Tags": () => openTagSwitcher(),
    },
    headerBarButton: {
        icon: "icons/Tag.svg",
        render: () => Object.keys(tagsMap).length > 0 ? {
            icon: "icons/Tag.svg",
            label: "Friend Tags",
            tooltip: "Search Friend Tags (&tag)",
            onClick: openTagSwitcher,
        } : null,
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
        const saved = await DataStore.get<string>(STORE_KEY);
        if (!started || typeof saved !== "string") return;
        try {
            const parsed: { tagName: string; userIds: string[]; }[] = JSON.parse(saved);
            tagsMap = Object.fromEntries(parsed.filter(tag => normalizeTag(tag.tagName) && Array.isArray(tag.userIds)).map(tag => [normalizeTag(tag.tagName), tag.userIds]));
        } catch {}
    },

    stop() {
        started = false;
        draftTag = "";
        for (const k of Object.keys(draftUsersByTag)) delete draftUsersByTag[k];
        for (const k of Object.keys(draftRenameByTag)) delete draftRenameByTag[k];
    },
});
