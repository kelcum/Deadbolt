/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    hotkey: {
        type: OptionType.STRING,
        description: "Key combination that hides and shows Discord, like Ctrl+Alt+H.",
        default: "Ctrl+Alt+H",
        isValid: (value: string) => /^((ctrl|alt|shift|meta)\+)+\w+$/i.test(value.replace(/\s/g, "")) || "Use at least one of Ctrl, Alt, Shift or Meta plus a key, like Ctrl+Alt+H."
    },
    hideTitle: {
        type: OptionType.BOOLEAN,
        description: "Also change the window title while hidden.",
        default: true
    }
});

let style: HTMLStyleElement | undefined;
let savedTitle: string | null = null;

function matches(e: KeyboardEvent) {
    const parts = settings.store.hotkey.toLowerCase().replace(/\s/g, "").split("+");
    const key = parts[parts.length - 1];
    return e.ctrlKey === parts.includes("ctrl") && e.altKey === parts.includes("alt") && e.shiftKey === parts.includes("shift") && e.metaKey === parts.includes("meta")
        && (e.key.toLowerCase() === key || e.code.toLowerCase() === `key${key}`);
}

function show() {
    style?.remove();
    style = undefined;
    if (savedTitle !== null) document.title = savedTitle;
    savedTitle = null;
}

function hide() {
    style = document.head.appendChild(document.createElement("style"));
    style.textContent = "html{background:#ececec!important}body{visibility:hidden!important}";
    if (settings.store.hideTitle) {
        savedTitle = document.title;
        document.title = "Untitled";
    }
}

function onKeyDown(e: KeyboardEvent) {
    if (e.repeat || !matches(e)) return;
    e.preventDefault();
    e.stopPropagation();
    if (style) show();
    else hide();
}

export default definePlugin({
    name: "PanicHide",
    description: "Press a hotkey to instantly hide Discord behind a blank screen, and press it again to bring it back.",
    tags: ["Privacy", "Shortcuts"],
    authors: [Devs.K3],
    settings,

    start() {
        window.addEventListener("keydown", onKeyDown, true);
    },

    stop() {
        window.removeEventListener("keydown", onKeyDown, true);
        show();
    }
});
