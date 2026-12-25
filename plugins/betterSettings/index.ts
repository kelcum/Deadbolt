import { definePluginSettings } from "@api/Settings";
import { listThemes } from "@api/Styles";
import { getUserSettings } from "@api/UserSettings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    disableFade: {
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
            if (!groups.some(group => group.length)) return;
            children.splice(0, children.length, ...[...groups, ...other, logout].filter(group => group.length));
        },
    },

    start() {
        if (settings.store.eagerLoad) {
            getUserSettings();
            listThemes();
        }
    },
});
