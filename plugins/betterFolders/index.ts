const { OptionType, definePlugin, definePluginSettings, ui, stores, userSettings, styles, native } = equicord;

const STYLE_CSS = `
.vc-betterFolders-sidebar {
    grid-area: betterFoldersSidebar;
}

.vc-betterFolders-nested-parent-list {
    height: auto !important;
    padding-bottom: 6px !important;
}

.vc-betterFolders-sidebar-grid {
    grid-template-columns: [start] min-content [guildsEnd] min-content [sidebarEnd] min-content [channelsEnd] 1fr [end];
    grid-template-areas:
        "titleBar titleBar titleBar titleBar"
        "guildsList betterFoldersSidebar notice notice"
        "guildsList betterFoldersSidebar channelsList page";
}
`;

const FolderIconDisplay = {
    Never: 0,
    Always: 1,
    MoreThanOneFolderExpanded: 2,
} as const;

let running = false;

function getNamedFolders(): any[] {
    const rawFolders = userSettings.get<any[]>("guild_folders", []);
    return Array.isArray(rawFolders)
        ? rawFolders.filter(f => f && (f.id != null || (Array.isArray(f.guild_ids) && f.guild_ids.length > 1)))
        : [];
}

function syncServerListButton(sidebarEnabled: boolean): void {
    if (!running) return;
    const count = getNamedFolders().length;
    const countSuffix = count > 0 ? ` · ${count} folder${count === 1 ? "" : "s"}` : "";
    ui.serverList.update("better-folders", {
        sidebar: sidebarEnabled,
        active: sidebarEnabled,
        color: sidebarEnabled ? "brand" : "default",
        tooltip: sidebarEnabled
            ? `BetterFolders (Sidebar Enabled${countSuffix})`
            : `BetterFolders (Sidebar Disabled${countSuffix})`,
    });
}

const settings = definePluginSettings({
    sidebar: {
        type: OptionType.BOOLEAN,
        description: "Display servers from folder on dedicated sidebar",
        restartNeeded: true,
        default: true,
        onChange(value) {
            syncServerListButton(value);
        },
    },
    sidebarAnim: {
        type: OptionType.BOOLEAN,
        description: "Animate opening the folder sidebar",
        default: true,
    },
    closeAllFolders: {
        type: OptionType.BOOLEAN,
        description: "Close all folders when selecting a server not in a folder",
        default: false,
    },
    closeAllHomeButton: {
        type: OptionType.BOOLEAN,
        description: "Close all folders when clicking on the home button",
        restartNeeded: true,
        default: false,
    },
    closeOthers: {
        type: OptionType.BOOLEAN,
        description: "Close other folders when opening a folder",
        default: false,
    },
    closeServerFolder: {
        type: OptionType.BOOLEAN,
        description: "Close folder when selecting a server in that folder",
        default: false,
    },
    forceOpen: {
        type: OptionType.BOOLEAN,
        description: "Force a folder to open when switching to a server of that folder",
        default: false,
    },
    keepIcons: {
        type: OptionType.BOOLEAN,
        description: "Keep showing guild icons in the primary guild bar folder when it's open in the BetterFolders sidebar",
        restartNeeded: true,
        default: false,
    },
    showFolderIcon: {
        type: OptionType.SELECT,
        description: "Show the folder icon above the folder guilds in the BetterFolders sidebar",
        default: FolderIconDisplay.Always,
        options: [
            { label: "Never", value: FolderIconDisplay.Never },
            { label: "Always", value: FolderIconDisplay.Always, default: true },
            { label: "When more than one folder is expanded", value: FolderIconDisplay.MoreThanOneFolderExpanded },
        ],
        restartNeeded: true,
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "BetterFolders",
    description: "Shows server folders on dedicated sidebar and adds folder related improvements",
    tags: ["Organisation", "Servers", "Appearance"],
    authors: [
        { name: "Juby210", id: "324622488644616195" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    settings,

    start() {
        running = true;
        cleanups.push(
            styles.register("better-folders", STYLE_CSS),
            userSettings.onChange(() => syncServerListButton(settings.store.sidebar)),
            ui.serverList.add("better-folders", {
                icon: "icons/Folder.svg",
                label: "Folders",
                tooltip: settings.store.sidebar ? "BetterFolders (Sidebar Enabled)" : "BetterFolders (Sidebar Disabled)",
                active: settings.store.sidebar,
                color: settings.store.sidebar ? "brand" : "default",
                sidebar: settings.store.sidebar,
                onClick() {
                    const namedFolders = getNamedFolders();
                    const guildCount = stores.guilds().length;
                    const folderSummary = namedFolders.length
                        ? namedFolders.slice(0, 12).map((f, i) => {
                            const ids: string[] = Array.isArray(f.guild_ids) ? f.guild_ids.map(String) : [];
                            const sample = ids
                                .slice(0, 3)
                                .map(id => stores.guild(id)?.name ?? id)
                                .join(", ");
                            const extra = ids.length > 3 ? `, +${ids.length - 3} more` : "";
                            return `• ${f.name || `Folder #${i + 1}`} (${ids.length} server${ids.length === 1 ? "" : "s"})${sample ? `: ${sample}${extra}` : ""}`;
                        }).join("\n")
                        : `No server folders detected across ${guildCount} cached server(s).`;

                    ui.modals.confirm({
                        title: "Better Folders",
                        body: [
                            `Dedicated Sidebar: ${settings.store.sidebar ? "Enabled" : "Disabled"}`,
                            `Close Others: ${settings.store.closeOthers ? "On" : "Off"} | Force Open: ${settings.store.forceOpen ? "On" : "Off"}`,
                            `Close All: ${settings.store.closeAllFolders ? "On" : "Off"} | Close Server Folder: ${settings.store.closeServerFolder ? "On" : "Off"}`,
                            `\nFolders (${namedFolders.length}):\n${folderSummary}`,
                        ].join("\n"),
                        confirmText: settings.store.sidebar ? "Disable Sidebar" : "Enable Sidebar",
                        onConfirm() {
                            settings.store.sidebar = !settings.store.sidebar;
                            syncServerListButton(settings.store.sidebar);
                            native.showToast?.(
                                `BetterFolders sidebar ${settings.store.sidebar ? "enabled" : "disabled"}.`,
                                "info",
                            );
                        },
                    });
                },
            }),
        );
        syncServerListButton(settings.store.sidebar);
    },

    stop() {
        running = false;
        while (cleanups.length) cleanups.pop()?.();
    },
});
