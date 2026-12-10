const { OptionType, definePlugin, definePluginSettings, storage, stores, native, ui, userSettings, messages } = equicord;

const STORAGE_KEY = "hiddenGuildIds";
const INDICATOR_ID = "hide-servers-indicator";

interface GuildFolder {
    id: string;
    name: string;
    guildIds: string[];
}

let active = false;
let draftGuildId = "";
let removeIndicator: (() => void) | null = null;
const cleanups: (() => void)[] = [];
const knownGuildNames = new Map<string, string>();

function loadHidden(): string[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string" && x.length > 0) : [];
}

function getGuildFolders(): GuildFolder[] {
    const raw = userSettings.get<unknown>("guild_folders", []);
    if (!Array.isArray(raw)) return [];
    const out: GuildFolder[] = [];
    for (const f of raw) {
        if (!f || typeof f !== "object") continue;
        const id = f.id != null ? String(f.id) : "";
        const guildIds = Array.isArray(f.guild_ids) ? f.guild_ids.map(String).filter(Boolean) : [];
        if (id && guildIds.length) {
            out.push({
                id,
                name: typeof f.name === "string" && f.name.trim() ? f.name.trim() : `Folder ${id}`,
                guildIds,
            });
        }
    }
    return out;
}

function getFolderForGuild(guildId: string): GuildFolder | undefined {
    return getGuildFolders().find(f => f.guildIds.includes(guildId));
}

function hiddenGuildOnlyIds(hidden: string[]): string[] {
    return hidden.filter(id => !id.startsWith("folder-"));
}

function indicatorMeta() {
    const hiddenGuilds = hiddenGuildOnlyIds(loadHidden());
    return {
        icon: "icons/EyeSlash.svg",
        tooltip: hiddenGuilds.length ? `Hidden Servers (${hiddenGuilds.length})` : "Hidden Servers",
        active: hiddenGuilds.length > 0,
        color: hiddenGuilds.length > 0 ? "brand" : "default",
    };
}

function updateIndicator() {
    if (!active) return;
    if (settings.store.showIndicator) {
        if (!removeIndicator) {
            removeIndicator = ui.serverList.add(INDICATOR_ID, {
                ...indicatorMeta(),
                onClick() {
                    const hidden = hiddenGuildOnlyIds(loadHidden());
                    if (!hidden.length) {
                        native.showToast?.("No hidden servers.", "info");
                        return;
                    }
                    const lines = hidden.map(id => {
                        const name = knownGuildNames.get(id) || stores.guild(id)?.name;
                        const folder = getFolderForGuild(id);
                        const suffix = folder ? ` [${folder.name}]` : "";
                        return name ? `• ${name} (${id})${suffix}` : `• ${id}${suffix}`;
                    });
                    ui.modals.confirm({
                        title: `Hidden Servers (${hidden.length})`,
                        body: `${lines.join("\n")}\n\nUnhide individual servers in HideServers settings, or reset all below.`,
                        confirmText: "Reset Hidden Servers",
                        onConfirm() {
                            saveHidden([]);
                            native.showToast?.("Cleared all hidden servers.", "success");
                        },
                    });
                },
            });
        } else {
            ui.serverList.update(INDICATOR_ID, indicatorMeta());
        }
    } else if (removeIndicator) {
        removeIndicator();
        removeIndicator = null;
    }
}

function saveHidden(ids: string[]): void {
    storage.set(STORAGE_KEY, [...new Set(ids)]);
    updateIndicator();
}

function restoreGuild(guildId: string): void {
    const folder = getFolderForGuild(guildId);
    const toRemove = new Set([guildId]);
    if (folder) toRemove.add(`folder-${folder.id}`);
    saveHidden(loadHidden().filter(id => !toRemove.has(id)));
}

function toggleGuildHidden(guildId: string) {
    const hidden = loadHidden();
    const name = knownGuildNames.get(guildId) || stores.guild(guildId)?.name || guildId;
    if (hidden.includes(guildId)) {
        restoreGuild(guildId);
        native.showToast?.(`Unhid server ${name}.`, "info");
    } else {
        saveHidden([...hidden, guildId]);
        native.showToast?.(`Hid server ${name}. Takes effect on next READY/session refresh.`, "info");
    }
}

function toggleFolderHidden(folder: GuildFolder) {
    const hidden = new Set(loadHidden());
    const allHidden = folder.guildIds.every(id => hidden.has(id));
    if (allHidden) {
        hidden.delete(`folder-${folder.id}`);
        for (const gid of folder.guildIds) hidden.delete(gid);
        saveHidden([...hidden]);
        native.showToast?.(`Unhid folder ${folder.name} (${folder.guildIds.length} servers).`, "info");
    } else {
        hidden.add(`folder-${folder.id}`);
        for (const gid of folder.guildIds) hidden.add(gid);
        saveHidden([...hidden]);
        native.showToast?.(`Hid folder ${folder.name} (${folder.guildIds.length} servers). Takes effect on next READY/session refresh.`, "info");
    }
}

const settings = definePluginSettings({
    showIndicator: {
        type: OptionType.BOOLEAN,
        description: "Show menu to unhide servers at the bottom of the list",
        default: true,
        onChange: updateIndicator,
    },
    guildsList: {
        type: OptionType.COMPONENT,
        description: "Remove hidden servers",
        render: (): Equicord.UiNode => {
            const hidden = hiddenGuildOnlyIds(loadHidden());
            const children: Equicord.UiNode[] = [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "input", id: "hs-add-input", value: draftGuildId, placeholder: "Server ID to hide", action: "draft" },
                        { type: "button", id: "hs-add-btn", label: "Hide Server", icon: "icons/EyeSlash.svg", variant: "primary", size: "small", action: "add" },
                    ],
                },
            ];
            if (hidden.length === 0) {
                children.push({ type: "text", text: "No hidden servers", size: 12, color: "muted" });
            } else {
                const foldersById = new Map<string, { folder: GuildFolder; guildIds: string[]; }>();
                const ungrouped: string[] = [];
                for (const id of hidden) {
                    const folder = getFolderForGuild(id);
                    if (folder) {
                        const existing = foldersById.get(folder.id);
                        if (existing) existing.guildIds.push(id);
                        else foldersById.set(folder.id, { folder, guildIds: [id] });
                    } else {
                        ungrouped.push(id);
                    }
                }

                for (const { folder, guildIds } of foldersById.values()) {
                    children.push({
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            { type: "text", text: folder.name, size: 13, weight: 600 },
                            { type: "button", id: `hs-unhide-folder-${folder.id}`, label: "Remove All", icon: "icons/Eye.svg", variant: "danger_secondary", size: "small", action: `unhide-folder:${folder.id}` },
                        ],
                    });
                    for (const id of guildIds) {
                        const name = knownGuildNames.get(id) || stores.guild(id)?.name;
                        const label = name ? `${name} (${id})` : id;
                        children.push({
                            type: "row",
                            gap: 8,
                            justify: "between",
                            children: [
                                { type: "text", text: label, size: 13 },
                                { type: "button", id: `hs-unhide-${id}`, label: "Unhide", icon: "icons/Eye.svg", variant: "secondary", size: "small", action: `unhide:${id}` },
                            ],
                        });
                    }
                }

                for (const id of ungrouped) {
                    const name = knownGuildNames.get(id) || stores.guild(id)?.name;
                    const label = name ? `${name} (${id})` : id;
                    children.push({
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            { type: "text", text: label, size: 13 },
                            { type: "button", id: `hs-unhide-${id}`, label: "Unhide", icon: "icons/Eye.svg", variant: "secondary", size: "small", action: `unhide:${id}` },
                        ],
                    });
                }
            }
            return { type: "card", gap: 8, padding: 10, bordered: true, children };
        },
        onAction: (action, value) => {
            if (action === "draft") {
                draftGuildId = (value ?? "").trim();
            } else if (action === "add" && draftGuildId) {
                saveHidden([...loadHidden(), draftGuildId]);
                draftGuildId = "";
            } else if (action.startsWith("unhide-folder:")) {
                const folderId = action.slice("unhide-folder:".length);
                const folder = getGuildFolders().find(f => f.id === folderId);
                if (folder) {
                    const drop = new Set([`folder-${folder.id}`, ...folder.guildIds]);
                    saveHidden(loadHidden().filter(id => !drop.has(id)));
                }
            } else if (action.startsWith("unhide:")) {
                const target = action.slice("unhide:".length);
                restoreGuild(target);
            }
        },
    },
    resetHidden: {
        type: OptionType.COMPONENT,
        description: "Remove all hidden guilds from the list",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [
                { type: "button", id: "hs-reset", label: "Reset Hidden Servers", icon: "icons/Trash.svg", variant: "danger", size: "small", action: "reset" },
            ],
        }),
        onAction: action => {
            if (action === "reset") {
                saveHidden([]);
                native.showToast?.("Cleared all hidden servers.");
            }
        },
    },
});

definePlugin({
    name: "HideServers",
    description: "Allows you to hide servers from the guild list and quick switcher by right clicking them",
    authors: [
        { name: "bep", id: "0" },
        { name: "Panniku", id: "703634705152606318" },
    ],
    tags: ["Servers", "Utility"],
    settings,

    start() {
        active = true;
        for (const g of stores.guilds()) {
            if (typeof g?.id === "string" && typeof g?.name === "string") {
                knownGuildNames.set(g.id, g.name);
            }
        }
        const onGuildMenu = (event: Equicord.UiClickEvent) => {
            const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
            if (!guildId) {
                native.showToast?.("No server in context.", "warning");
                return;
            }
            toggleGuildHidden(guildId);
        };
        for (const navId of ["guild-context", "guild-header-popout"] as const) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    id: "vc-hide-server",
                    label: "Hide / Unhide Server",
                    icon: "icons/EyeSlash.svg",
                    onClick: onGuildMenu,
                }),
            );
        }
        cleanups.push(
            ui.contextMenus.add("guild-context", {
                id: "vc-hide-folder",
                label: "Hide / Unhide Folder",
                icon: "icons/Folder.svg",
                onClick(event) {
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
                    const folder = guildId ? getFolderForGuild(guildId) : undefined;
                    if (!folder) {
                        native.showToast?.("This server is not inside a folder.", "info");
                        return;
                    }
                    toggleFolderHidden(folder);
                },
            }),
        );
        updateIndicator();
    },

    stop() {
        active = false;
        removeIndicator?.();
        removeIndicator = null;
        while (cleanups.length) cleanups.pop()?.();
        knownGuildNames.clear();
        draftGuildId = "";
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.guilds)) return;
            for (const g of data.guilds) {
                if (typeof g?.id === "string" && typeof g?.name === "string") knownGuildNames.set(g.id, g.name);
            }
            const hidden = new Set(loadHidden());
            if (hidden.size === 0) return;
            const before = data.guilds.length;
            data.guilds = data.guilds.filter((g: any) => !hidden.has(String(g?.id ?? "")));
            if (data.guilds.length !== before) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (typeof g?.id === "string" && typeof g?.name === "string") knownGuildNames.set(g.id, g.name);
            if (typeof g?.id === "string" && loadHidden().includes(g.id)) return false;
        },
    },

    commands: [
        {
            name: "hideserver",
            description: "Hide, unhide, list, or reset hidden servers",
            usage: "/hideserver <guildId|list|unhide <guildId>|reset>",
            execute(ctx) {
                const sub = (ctx.args[0] || "").trim().toLowerCase();
                if (!sub || sub === "list") {
                    const hidden = hiddenGuildOnlyIds(loadHidden());
                    if (!hidden.length) {
                        messages.sendBotMessage(ctx.channelId, "No servers are currently hidden.");
                    } else {
                        const lines = hidden.map(id => {
                            const name = knownGuildNames.get(id) || stores.guild(id)?.name;
                            return name ? `• ${name} (${id})` : `• ${id}`;
                        });
                        messages.sendBotMessage(ctx.channelId, `Hidden servers (${hidden.length}):\n${lines.join("\n")}`);
                    }
                    return { cancel: true };
                }
                if (sub === "reset") {
                    saveHidden([]);
                    messages.sendBotMessage(ctx.channelId, "Cleared all hidden servers.");
                    return { cancel: true };
                }
                if (sub === "unhide") {
                    const target = (ctx.args[1] || "").trim();
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /hideserver unhide <guildId>");
                        return { cancel: true };
                    }
                    restoreGuild(target);
                    messages.sendBotMessage(ctx.channelId, `Unhid server ${target}.`);
                    return { cancel: true };
                }
                toggleGuildHidden(ctx.args[0].trim());
                return { cancel: true };
            },
        },
    ],
});
