const { OptionType, definePlugin, definePluginSettings, ui, styles, native } = equicord;

const PANEL_ORDER = [
    { id: "guildBar", classId: "guild-bar", label: "Guild Bar", key: "guildBarCollapsed" },
    { id: "channelList", classId: "channel-list", label: "Channel List", key: "channelListCollapsed" },
    { id: "membersList", classId: "members-list", label: "Members List", key: "membersListCollapsed" },
    { id: "chatButtons", classId: "chat-buttons", label: "Message Buttons", key: "chatButtonsCollapsed" },
    { id: "titleBar", classId: "title-bar", label: "Title Bar", key: "titleBarCollapsed" },
    { id: "headerBar", classId: "header-bar", label: "Header Bar", key: "headerBarCollapsed" },
    { id: "userArea", classId: "user-area", label: "User Area", key: "userAreaCollapsed" },
] as const;

type PanelEntry = typeof PANEL_ORDER[number];

let started = false;
let removeHeaderBtn: (() => void) | null = null;
let removeChatRestoreBtn: (() => void) | null = null;
let removeMenuUnsubs: Array<() => void> = [];
let removeStyle: (() => void) | null = null;

function hasAnyCollapsed(): boolean {
    const s = settings.store;
    return PANEL_ORDER.some(p => Boolean(s[p.key]));
}

function buildCollapsibleCss(): string {
    const s = settings.store;
    const rules: string[] = [
        `:root {`,
        `  --vc-cui-peek-size: 12px;`,
        `  --vc-cui-user-area-collapsed-width: 52px;`,
        `  --vc-cui-header-bar-height: 32px;`,
        `  --vc-cui-collapsed-block-size: 8px;`,
        `  --vc-cui-members-list-expanded-width: 240px;`,
        `  --vc-cui-title-bar-expanded-height: 46px;`,
        `  --vc-cui-transition: 140ms ease;`,
        `}`,
    ];

    if (s.guildBarCollapsed) {
        rules.push(`[data-vc-collapsible-ui-guild-bar], [aria-label="Servers sidebar"] { width: var(--vc-cui-peek-size) !important; min-width: var(--vc-cui-peek-size) !important; opacity: 0.01; transition: opacity var(--vc-cui-transition); }`);
        rules.push(`[data-vc-collapsible-ui-guild-bar]:hover, [aria-label="Servers sidebar"]:hover { width: auto !important; opacity: 1; }`);
    }
    if (s.channelListCollapsed) {
        rules.push(`[data-vc-collapsible-ui-channel-list] { width: var(--vc-cui-peek-size) !important; min-width: var(--vc-cui-peek-size) !important; opacity: 0.01; transition: opacity var(--vc-cui-transition); }`);
        rules.push(`[data-vc-collapsible-ui-channel-list]:is(:hover, :focus-within) { width: var(--custom-guild-sidebar-width, 312px) !important; opacity: 1; }`);
    }
    if (s.membersListCollapsed) {
        rules.push(`[data-vc-collapsible-ui-members-list] { width: var(--vc-cui-peek-size) !important; min-width: var(--vc-cui-peek-size) !important; opacity: 0.01; transition: opacity var(--vc-cui-transition); }`);
        rules.push(`[data-vc-collapsible-ui-members-list]:is(:hover, :focus-within) { width: var(--vc-cui-members-list-expanded-width) !important; opacity: 1; }`);
    }
    if (s.chatButtonsCollapsed) {
        rules.push(`.vc-collapsible-ui-chat-buttons-collapsed .vc-collapsible-ui-chat-buttons-items { opacity: 0; pointer-events: none; transform: translateY(-50%) scaleX(0); }`);
        rules.push(`.vc-collapsible-ui-chat-buttons-collapsed:is(:hover, :focus-within) .vc-collapsible-ui-chat-buttons-items { opacity: 1; pointer-events: auto; transform: translateY(-50%) scaleX(1); }`);
    }
    if (s.titleBarCollapsed) {
        rules.push(`[data-vc-collapsible-ui-title-bar] { height: var(--vc-cui-collapsed-block-size) !important; opacity: 0.01 !important; overflow: hidden; }`);
        rules.push(`[data-vc-collapsible-ui-title-bar]:is(:hover, :focus-within) { height: var(--vc-cui-title-bar-expanded-height) !important; opacity: 1 !important; }`);
    }
    if (s.headerBarCollapsed) {
        rules.push(`[data-vc-collapsible-ui-header-bar] { height: var(--vc-cui-collapsed-block-size) !important; opacity: 0.01; }`);
        rules.push(`[data-vc-collapsible-ui-header-bar]:is(:hover, :focus-within) { height: var(--vc-cui-header-bar-height) !important; opacity: 1; }`);
    }
    if (s.userAreaCollapsed) {
        rules.push(`[data-vc-collapsible-ui-user-area] { height: var(--vc-cui-peek-size) !important; opacity: 0.01; overflow: hidden; }`);
        rules.push(`[data-vc-collapsible-ui-user-area]:is(:hover, :focus-within) { height: auto !important; opacity: 1; }`);
    } else if (s.detachUserArea) {
        const x = Number.isFinite(s.detachedUserAreaX) && s.detachedUserAreaX >= 0 ? Math.round(s.detachedUserAreaX) : 24;
        const y = Number.isFinite(s.detachedUserAreaY) && s.detachedUserAreaY >= 0 ? Math.round(s.detachedUserAreaY) : 88;
        rules.push(`[data-vc-collapsible-ui-user-area-detached] { position: fixed !important; left: 0 !important; top: 0 !important; transform: translate3d(${x}px, ${y}px, 0); z-index: 2 !important; }`);
    }

    return rules.join("\n");
}

function openCollapsibleOverview(): void {
    const s = settings.store;
    const currentlyCollapsed = hasAnyCollapsed();
    const statusLines = PANEL_ORDER.map(panel => {
        const collapsed = Boolean(s[panel.key]);
        const suffix = panel.id === "userArea" && s.detachUserArea && !collapsed ? " (Detached)" : "";
        return `${panel.label}: ${collapsed ? "Collapsed" : "Expanded"}${suffix}`;
    });

    ui.modals.confirm({
        title: "Collapsible UI",
        body: statusLines.join("\n"),
        confirmText: currentlyCollapsed ? "Expand All Panels" : "Collapse Sidebars",
        onConfirm() {
            if (!started) return;
            if (currentlyCollapsed) {
                for (const panel of PANEL_ORDER) {
                    s[panel.key] = false;
                }
                syncUiState();
                native.showToast?.("CollapsibleUI: expanded all panels.", "info");
            } else {
                s.channelListCollapsed = true;
                s.membersListCollapsed = true;
                syncUiState();
                native.showToast?.("CollapsibleUI: collapsed channel & member sidebars.", "info");
            }
        },
    });
}

function togglePanel(panel: PanelEntry): void {
    const next = !settings.store[panel.key];
    settings.store[panel.key] = next;
    syncUiState();
    native.showToast?.(`CollapsibleUI: ${panel.label} ${next ? "collapsed" : "expanded"}.`, "info");
}

function syncUiState(): void {
    if (!started) return;
    const anyCollapsed = hasAnyCollapsed();
    const collapsedCount = PANEL_ORDER.filter(p => Boolean(settings.store[p.key])).length;

    ui.headerBar.update("collapsible-ui", {
        icon: anyCollapsed ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
        tooltip: anyCollapsed
            ? `Collapsible UI (${collapsedCount} panel${collapsedCount === 1 ? "" : "s"} collapsed)`
            : "Collapsible UI",
        active: anyCollapsed,
        color: anyCollapsed ? "brand" : "default",
    });

    for (const panel of PANEL_ORDER) {
        const collapsed = Boolean(settings.store[panel.key]);
        ui.contextMenus.update("vc-collapsible-ui-toolbar-menu", `vc-collapsible-ui-${panel.classId}`, {
            label: `${collapsed ? "[ ] " : "[x] "}${panel.label}`,
            icon: collapsed ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
        });
    }

    if (settings.store.chatButtonsCollapsed && !removeChatRestoreBtn) {
        removeChatRestoreBtn = ui.chatButtons.add("collapsible-ui-restore", {
            icon: "icons/PanelOpen.svg",
            tooltip: "Collapsible UI: Restore Message Buttons",
            onClick() {
                settings.store.chatButtonsCollapsed = false;
                syncUiState();
                native.showToast?.("CollapsibleUI: Message Buttons expanded.", "info");
            },
        });
    } else if (!settings.store.chatButtonsCollapsed && removeChatRestoreBtn) {
        removeChatRestoreBtn();
        removeChatRestoreBtn = null;
    }

    removeStyle?.();
    removeStyle = styles.register("collapsible-ui", buildCollapsibleCss());
}

const settings = definePluginSettings({
    detachUserArea: {
        type: OptionType.BOOLEAN,
        description: "Detach the user area so it can be moved freely when it is not collapsed.",
        default: false,
        onChange: () => syncUiState(),
    },
    detachedUserAreaX: {
        type: OptionType.NUMBER,
        description: "Persist the detached user area x position.",
        default: -1,
        hidden: true,
        onChange: () => syncUiState(),
    },
    detachedUserAreaY: {
        type: OptionType.NUMBER,
        description: "Persist the detached user area y position.",
        default: -1,
        hidden: true,
        onChange: () => syncUiState(),
    },
    guildBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the guild bar as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncUiState(),
    },
    channelListCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the channel list as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncUiState(),
    },
    membersListCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the members list as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncUiState(),
    },
    chatButtonsCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the message button row as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncUiState(),
    },
    titleBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the title bar as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncUiState(),
    },
    headerBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the header bar as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncUiState(),
    },
    userAreaCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the user area as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncUiState(),
    },
});

definePlugin({
    name: "CollapsibleUI",
    description: "Native collapsible channel, member, chat button, and user area surfaces.",
    tags: ["Appearance", "Customisation", "Chat", "Servers"],
    authors: [{ name: "Benjii", id: "463702169443368970" }],
    settings,

    start() {
        started = true;
        const anyCollapsed = hasAnyCollapsed();
        removeHeaderBtn = ui.headerBar.add("collapsible-ui", {
            location: "channeltoolbar",
            priority: 25,
            icon: anyCollapsed ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
            tooltip: "Collapsible UI",
            active: anyCollapsed,
            color: anyCollapsed ? "brand" : "default",
            onClick: openCollapsibleOverview,
            onContextMenu: openCollapsibleOverview,
        });

        removeMenuUnsubs = PANEL_ORDER.map(panel => {
            const collapsed = Boolean(settings.store[panel.key]);
            return ui.contextMenus.add("vc-collapsible-ui-toolbar-menu", {
                id: `vc-collapsible-ui-${panel.classId}`,
                label: `${collapsed ? "[ ] " : "[x] "}${panel.label}`,
                icon: collapsed ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
                onClick: () => togglePanel(panel),
            });
        });

        syncUiState();
    },

    stop() {
        started = false;
        removeHeaderBtn?.();
        removeHeaderBtn = null;
        removeChatRestoreBtn?.();
        removeChatRestoreBtn = null;
        for (const unsub of removeMenuUnsubs) unsub();
        removeMenuUnsubs = [];
        removeStyle?.();
        removeStyle = null;
    },
});
