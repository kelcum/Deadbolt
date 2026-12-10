const { OptionType, definePlugin, definePluginSettings, styles, ui, commands, userSettings } = equicord;

const NO_FADE_CSS = `
[class*="layer"],
[class*="standardSidebarView"],
[data-mana-component="layer-modal"] {
    transition: none !important;
    animation: none !important;
}
`;

let running = false;
let removeFadeStyle: (() => void) | null = null;
let removeCogMenu: (() => void) | null = null;

function syncFadeStyle(enabled: boolean): void {
    removeFadeStyle?.();
    removeFadeStyle = null;
    if (!running || !enabled) return;
    removeFadeStyle = styles.register("better-settings-no-fade", NO_FADE_CSS);
}

function syncCogMenu(enabled: boolean): void {
    removeCogMenu?.();
    removeCogMenu = null;
    if (!running || !enabled) return;
    removeCogMenu = ui.contextMenus.add("user-settings-cog", {
        id: "vc-better-settings-overview",
        label: "Equicord Settings Overview",
        icon: "icons/Settings.svg",
        onClick() {
            const themes = styles.listThemes();
            const quickCssLen = styles.getQuickCss().trim().length;
            const activeStyles = styles.list().filter(s => s.enabled).length;
            const cmdCount = commands.list().length;
            ui.modals.alert(
                "Equicord Settings",
                [
                    `Disable Fade Animation: ${settings.store.disableFade ? "Enabled" : "Disabled"}`,
                    `Organize Settings Menu: ${settings.store.organizeMenu ? "Enabled" : "Disabled"}`,
                    `Eager Load: ${settings.store.eagerLoad ? "Enabled" : "Disabled"}`,
                    "",
                    `Installed Themes: ${themes.length}${themes.length ? ` (${themes.slice(0, 6).join(", ")}${themes.length > 6 ? ", ..." : ""})` : ""}`,
                    `QuickCSS: ${quickCssLen > 0 ? `${quickCssLen} chars` : "Empty"}`,
                    `Active Plugin Stylesheets: ${activeStyles}`,
                    `Registered Commands: ${cmdCount}`,
                ].join("\n"),
            );
        },
    });
}

const settings = definePluginSettings({
    disableFade: {
        description: "Disable the crossfade animation",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
        onChange(value) {
            syncFadeStyle(value);
        },
    },
    organizeMenu: {
        description: "Organizes the settings cog context menu into categories",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
        onChange(value) {
            syncCogMenu(value);
        },
    },
    eagerLoad: {
        description: "Removes the loading delay when opening the menu for the first time",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "BetterSettings",
    description: "Enhances your settings-menu-opening experience",
    tags: ["Appearance", "Customisation", "Organisation"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],
    settings,

    start() {
        running = true;
        syncFadeStyle(settings.store.disableFade);
        syncCogMenu(settings.store.organizeMenu);
        if (settings.store.eagerLoad) {
            // Warm cached user settings and themes lists so opening settings is instant.
            userSettings.getAll();
            styles.listThemes();
        }
    },

    stop() {
        running = false;
        removeFadeStyle?.();
        removeFadeStyle = null;
        removeCogMenu?.();
        removeCogMenu = null;
    },
});
