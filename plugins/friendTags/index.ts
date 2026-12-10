const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "FriendTags_tags";
let tagsMap: Record<string, string[]> = {};
let draftTag = "";
const draftUsersByTag: Record<string, string> = {};
const draftRenameByTag: Record<string, string> = {};
const menuCleanups: (() => void)[] = [];
let started = false;

function normalizeTag(raw: string): string {
    const tag = raw.trim().replace(/^&/, "").replace(/\s+/g, " ").trim().toLowerCase();
    if (!tag || tag.length > 32 || tag.includes("&") || tag.includes(":")) return "";
    if (Object.hasOwn(Object.prototype, tag) || tag === "__proto__" || tag === "constructor" || tag === "prototype") return "";
    return tag;
}

function parseUsertags(text: string): string[] {
    const matches = text.match(/&([^&]+)/g);
    if (!matches) {
        const single = normalizeTag(text);
        return single ? [single] : [];
    }
    return matches.map(m => normalizeTag(m.slice(1))).filter(Boolean);
}

function toggleUserInTag(tag: string, userId: string): boolean {
    if (!Object.hasOwn(tagsMap, tag)) return false;
    const members = new Set(tagsMap[tag]);
    const removing = members.has(userId);
    if (removing) members.delete(userId);
    else members.add(userId);
    tagsMap[tag] = [...members];
    void dataStore.set(STORE_KEY, tagsMap);
    return !removing;
}

function syncContextMenus(): void {
    while (menuCleanups.length) menuCleanups.pop()?.();
    if (!started) return;

    menuCleanups.push(
        ui.contextMenus.add("user-context", {
            icon: "icons/Tags.svg",
            id: "vc-friend-tags",
            label: "Manage Friend Tags",
            onClick(event) {
                const userId = event.userId;
                if (!userId) return;
                const user = stores.user(userId);
                const name = user?.global_name || user?.username || userId;
                const names = Object.keys(tagsMap);
                const requestedTag = normalizeTag(native.readClipboard?.() ?? "");
                const tag = Object.hasOwn(tagsMap, requestedTag) ? requestedTag : names.length === 1 ? names[0] : "";
                const assigned = Object.entries(tagsMap).filter(([, ids]) => ids.includes(userId)).map(([t]) => `&${t}`);
                if (!tag) {
                    const available = names.map(t => `&${t}`).join(", ") || "None";
                    ui.modals.alert(
                        `Friend Tags — ${name}`,
                        `Assigned: ${assigned.join(", ") || "None"}\nAvailable: ${available}\n\nUse the per-tag items in the user menu or /friendtag add <tag> ${userId}.`,
                    );
                    return;
                }
                const remove = tagsMap[tag].includes(userId);
                ui.modals.confirm({
                    title: `Friend Tags — ${name}`,
                    body: remove ? `Remove &${tag} from ${name}?` : `Add &${tag} to ${name}?`,
                    confirmText: remove ? "Remove Tag" : "Add Tag",
                    onConfirm() {
                        toggleUserInTag(tag, userId);
                    },
                });
            },
        }),
    );

    for (const tag of Object.keys(tagsMap)) {
        menuCleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/Tag.svg",
                id: `vc-tag-${tag}`,
                label: `Toggle Tag &${tag}`,
                onClick(event) {
                    const userId = event.userId;
                    if (!userId) return;
                    const user = stores.user(userId);
                    const name = user?.global_name || user?.username || userId;
                    const added = toggleUserInTag(tag, userId);
                    native.showToast?.(
                        added ? `Added ${name} to &${tag}` : `Removed ${name} from &${tag}`,
                        "success",
                    );
                },
            }),
        );
    }
}

const settings = definePluginSettings({
    tagConfiguration: {
        type: OptionType.COMPONENT,
        description: "The tag configuration component",
        render(): Equicord.UiNode {
            const cards: Equicord.UiNode[] = Object.entries(tagsMap).map(([tag, ids]) => {
                const userButtons: Equicord.UiNode[] = ids.map(uid => {
                    const u = stores.user(uid);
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
                void dataStore.set(STORE_KEY, tagsMap);
                syncContextMenus();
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
                void dataStore.set(STORE_KEY, tagsMap);
                syncContextMenus();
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
                void dataStore.set(STORE_KEY, tagsMap);
            } else if (action.startsWith("remove-user:")) {
                const rest = action.slice("remove-user:".length);
                const sep = rest.indexOf(":");
                if (sep === -1) return;
                const tag = rest.slice(0, sep);
                const uid = rest.slice(sep + 1);
                if (!Object.hasOwn(tagsMap, tag)) return;
                tagsMap[tag] = tagsMap[tag].filter(id => id !== uid);
                void dataStore.set(STORE_KEY, tagsMap);
            } else if (action.startsWith("remove:")) {
                const tag = action.slice(7);
                if (!Object.hasOwn(tagsMap, tag)) return;
                ui.modals.confirm({
                    title: "Remove Tag",
                    body: `Remove &${tag} from all friends?`,
                    confirmText: "Remove Tag",
                    onConfirm() {
                        delete tagsMap[tag];
                        delete draftUsersByTag[tag];
                        delete draftRenameByTag[tag];
                        void dataStore.set(STORE_KEY, tagsMap);
                        syncContextMenus();
                    },
                });
            }
        },
    },
});

definePlugin({
    name: "FriendTags",
    description: "Allows you to filter by custom tags in the quick switcher by starting a search with &",
    tags: ["Shortcuts"],
    authors: [{ name: "Samwich", id: "976176454511509554" }],
    settings,

    async start() {
        started = true;
        const saved = await dataStore.get<Record<string, string[]>>(STORE_KEY);
        if (!started) return;
        if (saved && typeof saved === "object") tagsMap = { ...saved };
        syncContextMenus();
    },

    stop() {
        started = false;
        draftTag = "";
        for (const k of Object.keys(draftUsersByTag)) delete draftUsersByTag[k];
        for (const k of Object.keys(draftRenameByTag)) delete draftRenameByTag[k];
        while (menuCleanups.length) menuCleanups.pop()?.();
    },

    commands: [
        {
            name: "friendtag",
            description: "Add, remove, rename, delete, or search friends by custom tag",
            usage: "/friendtag <add|remove|rename|delete|find|list> [tag] [userId|newTag]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const tag = normalizeTag(ctx.args[1] ?? "");
                const arg2 = ctx.args[2] ?? "";
                const userId = arg2.replace(/\D/g, "") || "";
                if (sub === "add" && tag && userId) {
                    const isNew = !Object.hasOwn(tagsMap, tag);
                    const list = tagsMap[tag] ?? [];
                    if (!list.includes(userId)) list.push(userId);
                    tagsMap[tag] = list;
                    void dataStore.set(STORE_KEY, tagsMap);
                    if (isNew) syncContextMenus();
                    messages.sendBotMessage(ctx.channelId, `Tagged user ${userId} with &${tag}.`);
                } else if (sub === "remove" && tag && userId) {
                    tagsMap[tag] = (tagsMap[tag] ?? []).filter(id => id !== userId);
                    void dataStore.set(STORE_KEY, tagsMap);
                    messages.sendBotMessage(ctx.channelId, `Removed &${tag} from user ${userId}.`);
                } else if (sub === "rename" && tag && arg2) {
                    const nextTag = normalizeTag(arg2);
                    if (!Object.hasOwn(tagsMap, tag)) {
                        messages.sendBotMessage(ctx.channelId, `Tag &${tag} does not exist.`);
                    } else if (!nextTag || Object.hasOwn(tagsMap, nextTag)) {
                        messages.sendBotMessage(ctx.channelId, `Invalid or existing target tag "${arg2}".`);
                    } else {
                        tagsMap[nextTag] = tagsMap[tag];
                        delete tagsMap[tag];
                        void dataStore.set(STORE_KEY, tagsMap);
                        syncContextMenus();
                        messages.sendBotMessage(ctx.channelId, `Renamed tag &${tag} to &${nextTag}.`);
                    }
                } else if (sub === "delete" && tag) {
                    if (!Object.hasOwn(tagsMap, tag)) {
                        messages.sendBotMessage(ctx.channelId, `Tag &${tag} does not exist.`);
                    } else {
                        delete tagsMap[tag];
                        delete draftUsersByTag[tag];
                        delete draftRenameByTag[tag];
                        void dataStore.set(STORE_KEY, tagsMap);
                        syncContextMenus();
                        messages.sendBotMessage(ctx.channelId, `Deleted tag &${tag}.`);
                    }
                } else if (sub === "find") {
                    const queryText = ctx.args.slice(1).join(" ");
                    const queryTags = parseUsertags(queryText);
                    if (!queryTags.length) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /friendtag find <&tag1 [&tag2 ...]>");
                        return { cancel: true };
                    }
                    const matched = new Set<string>();
                    for (const t of queryTags) {
                        for (const id of tagsMap[t] ?? []) matched.add(id);
                    }
                    const names = [...matched].map(id => {
                        const u = stores.user(id);
                        return u?.global_name || u?.username || id;
                    });
                    const tagLabel = queryTags.map(t => `&${t}`).join(" ");
                    messages.sendBotMessage(ctx.channelId, names.length ? `${tagLabel}: ${names.join(", ")}` : `No friends tagged ${tagLabel}.`);
                } else {
                    const lines = Object.entries(tagsMap).map(([t, ids]) => `&${t} (${ids.length})`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Friend tags: ${lines.join(", ")}` : "No friend tags configured.");
                }
                return { cancel: true };
            },
        },
    ],
});
