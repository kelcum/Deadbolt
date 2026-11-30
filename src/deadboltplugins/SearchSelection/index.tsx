/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { ComponentDispatch, Menu } from "@webpack/common";

export function runSearch(query: string) {
    ComponentDispatch.dispatch("SET_SEARCH_QUERY", { query, replace: true, performSearch: true });
}

const patchMessageMenu: NavContextMenuPatchCallback = children => {
    const text = window.getSelection()?.toString().replace(/\s+/g, " ").trim();
    if (!text || text.length > 200) return;
    const label = text.length > 30 ? `${text.slice(0, 30)}…` : text;
    children.push(
        <Menu.MenuItem
            id="vc-search-selection"
            label={`Search for “${label}”`}
            action={() => runSearch(text.includes(" ") ? `"${text.replaceAll('"', "")}"` : text)}
        />
    );
};

export default definePlugin({
    name: "SearchSelection",
    description: "Select text in a message, right click it and pick Search to look for it in this channel's search.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],

    contextMenus: {
        message: patchMessageMenu
    }
});
