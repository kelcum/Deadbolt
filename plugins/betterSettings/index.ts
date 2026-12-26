import { plugins } from "@api/PluginManager";
import { definePluginSettings, Settings } from "@api/Settings";
import { listThemes } from "@api/Styles";
import { getUserSettings } from "@api/UserSettings";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    disableFade: {
        hidden: true,
        description: "Disable the crossfade animation",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    organizeMenu: {
        description: "Organizes the settings cog context menu into categories",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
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
    authors: [Devs.Kyuuhachi],
    isVencord: true,
    settings,

    contextMenus: {
        "user-settings-cog"(children) {
            if (!settings.store.organizeMenu) return;

            const categories = [
                ["User Settings", "My Account", "Profiles", "Content & Social", "Privacy & Safety", "Data & Privacy", "Family Center", "Authorized Apps", "Devices", "Connections", "Clips"],
                ["Nitro", "Server Boost", "Subscriptions", "Gift Inventory", "Billing"],
                ["Appearance", "Accessibility", "Voice & Video", "Chat", "Text & Images", "Notifications", "Keybinds", "Language", "Windows Settings", "Streamer Mode", "Advanced"],
                ["Activity Privacy", "Registered Games", "Game Overlay"],
                ["Log Out"],
            ];
            const groups = categories.map((): Equicord.ContextMenuRow[] => []);
            const other: Equicord.ContextMenuRow[][] = [];
            for (const group of children) {
                if (!group) continue;
                const rest: Equicord.ContextMenuRow[] = [];
                for (const row of Array.isArray(group) ? group : [group]) {
                    const index = categories.findIndex(labels => labels.includes(row.label ?? ""));
                    if (index < 0 || row.native === undefined) rest.push(row);
                    else groups[index].push(row);
                }
                if (rest.length) other.push(rest);
            }
            const logout = groups.pop()!;
            const shortcuts: Equicord.ContextMenuRow[] = [];
            const enabled = Reflect.ownKeys(plugins).filter((name): name is string => {
                if (typeof name !== "string" || name.endsWith("API")) return false;
                const plugin = plugins[name];
                return plugin?.started && !plugin.required;
            });
            if (enabled.length) shortcuts.push({
                id: "better-settings-plugins", label: "Deadbolt Plugins",
                children: enabled.sort((a, b) => a.localeCompare(b)).map(name => ({
                    id: "plugin:" + name, label: name,
                    onClick() {
                        openModal({ title: name, size: "lg", body: { type: "plugin_settings", name } });
                    },
                })),
            });
            const themes: Equicord.ContextMenuChildItem[] = [{
                id: "quick-css", label: "QuickCSS", checked: Boolean(Settings.useQuickCss),
                onClick() { Settings.useQuickCss = !Settings.useQuickCss; },
            }];
            for (const file of listThemes().sort()) {
                if (!file.endsWith(".css") || file === "source.theme.css") continue;
                themes.push({
                    id: "theme:" + file, label: Settings.themeNames?.[file] ?? file.replace(/(?:\.theme)?\.css$/, ""),
                    checked: Settings.enabledThemes?.includes(file) ?? false,
                    onClick() {
                        const active: string[] = Settings.enabledThemes ?? [];
                        Settings.enabledThemes = active.includes(file) ? active.filter(id => id !== file) : [...active, file];
                    },
                });
            }
            shortcuts.push({ id: "better-settings-themes", label: "Deadbolt Themes", children: themes });
            children.splice(0, children.length, ...[...groups, ...other, shortcuts, logout].filter(group => group.length));
        },
    },

    start() {
        if (settings.store.eagerLoad) {
            getUserSettings();
            listThemes();
        }
    },
});
