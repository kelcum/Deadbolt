/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { HeaderBarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType, PluginNative } from "@utils/types";
import { showToast } from "@webpack/common";

const Native = VencordNative.pluginHelpers.AlwaysOnTop as PluginNative<typeof import("./native")>;

const settings = definePluginSettings({
    onTop: {
        type: OptionType.BOOLEAN,
        description: "Keep the Discord window above other windows.",
        default: false,
        onChange: (on: boolean) => void Native.setOnTop(on)
    },
    useKey: {
        type: OptionType.BOOLEAN,
        description: "Toggle it with Ctrl+Alt+T.",
        default: true
    }
});

const KEYS: "onTop"[] = ["onTop"];

function toggle() {
    settings.store.onTop = !settings.store.onTop;
    showToast({ text: settings.store.onTop ? "Discord stays on top of other windows." : "Discord no longer stays on top.", variant: "success" });
}

function PinIcon({ width = 20, height = 20, filled }: { width?: number; height?: number; filled?: boolean; }) {
    return (
        <svg width={width} height={height} viewBox="0 0 24 24" fill={filled ? "currentColor" : "none"} stroke="currentColor" strokeWidth="2" strokeLinejoin="round">
            <path d="M9 3h6l-1 6 4 4H6l4-4-1-6ZM12 13v8" />
        </svg>
    );
}

function OnTopIcon({ width, height }: { width?: number; height?: number; }) {
    const { onTop } = settings.use(KEYS);
    return <PinIcon width={width} height={height} filled={onTop} />;
}

function OnTopButton() {
    const { onTop } = settings.use(KEYS);
    return (
        <HeaderBarButton
            icon={OnTopIcon}
            tooltip={onTop ? "Stop keeping Discord on top" : "Keep Discord on top"}
            onClick={toggle}
            selected={onTop}
        />
    );
}

function onKeyDown(e: KeyboardEvent) {
    if (!settings.store.useKey || e.repeat || !e.ctrlKey || !e.altKey || e.shiftKey || e.metaKey || e.code !== "KeyT") return;
    e.preventDefault();
    toggle();
}

export default definePlugin({
    name: "AlwaysOnTop",
    description: "Keeps the Discord window above your other windows, with a button in the top bar and Ctrl+Alt+T to switch it.",
    tags: ["Utility", "Shortcuts"],
    authors: [Devs.K3],
    settings,

    headerBarButton: {
        icon: PinIcon,
        render: OnTopButton
    },

    toolboxActions: {
        "Toggle always on top": toggle
    },

    start() {
        if (settings.store.onTop) void Native.setOnTop(true);
        document.addEventListener("keydown", onKeyDown);
    },

    stop() {
        document.removeEventListener("keydown", onKeyDown);
        void Native.setOnTop(false);
    }
});
