/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { HeaderBarButton } from "@api/HeaderBar";
import { plugins } from "@api/PluginManager";
import { definePluginSettings } from "@api/Settings";
import { openPluginModal } from "@components/settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { ComponentDispatch, ContextMenuApi, Menu } from "@webpack/common";

const settings = definePluginSettings({
    searches: {
        type: OptionType.STRING,
        description: "Your saved searches, one per line, written as Name = search. For example: Links = has: link.",
        multiline: true,
        default: "Links = has: link\nFiles = has: file\nImages = has: image"
    }
});

function saved() {
    return settings.store.searches.split("\n").flatMap(line => {
        const at = line.indexOf("=");
        const name = line.slice(0, at).trim();
        const query = line.slice(at + 1).trim();
        return at > 0 && name && query ? [{ name, query }] : [];
    });
}

function SearchesMenu() {
    const searches = saved();
    return (
        <Menu.Menu navId="vc-saved-searches" onClose={ContextMenuApi.closeContextMenu} aria-label="Saved searches">
            <Menu.MenuGroup label="Saved searches">
                {searches.map(({ name, query }, i) => (
                    <Menu.MenuItem
                        key={i}
                        id={`vc-saved-search-${i}`}
                        label={name}
                        subtext={query}
                        action={() => ComponentDispatch.dispatch("SET_SEARCH_QUERY", { query: `${query} `, replace: true, performSearch: true })}
                    />
                ))}
            </Menu.MenuGroup>
            <Menu.MenuGroup>
                <Menu.MenuItem id="vc-saved-search-edit" label="Edit Saved Searches" action={() => openPluginModal(plugins.SavedSearches)} />
            </Menu.MenuGroup>
        </Menu.Menu>
    );
}

function SearchIcon({ width, height }: { width?: number | string; height?: number | string; }) {
    return (
        <svg width={width} height={height} viewBox="0 0 24 24" fill="currentColor">
            <path d="M10 3a7 7 0 1 0 4.2 12.6l4.6 4.6a1 1 0 0 0 1.4-1.4l-4.6-4.6A7 7 0 0 0 10 3Zm-5 7a5 5 0 1 1 10 0 5 5 0 0 1-10 0Z" />
            <path d="M18 2l.7 1.6 1.6.7-1.6.7L18 6.6l-.7-1.6-1.6-.7 1.6-.7L18 2Z" />
        </svg>
    );
}

export default definePlugin({
    name: "SavedSearches",
    description: "Keep a list of searches you run often and run any of them from a button in the top bar.",
    tags: ["Utility", "Shortcuts"],
    authors: [Devs.K3],
    settings,

    headerBarButton: {
        icon: SearchIcon,
        render: () => <HeaderBarButton icon={SearchIcon} tooltip="Saved Searches" onClick={e => ContextMenuApi.openContextMenu(e, () => <SearchesMenu />)} />
    }
});
