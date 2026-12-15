import { badges } from "@api/Badges";
import { commands } from "@api/Commands";
import { dataStore } from "@api/DataStore";
import { native } from "@api/Native";
import { Settings } from "@api/Settings";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const KNOWN_KEY = "NewPluginsManager_knownPlugins";
const LEGACY_KEY = "NewPluginsManager_KnownPlugins";

let newlyDiscovered: string[] = [];
let hasSeen = false;
let fallbackTimer: number | undefined;
let running = false;

function collectCurrentPlugins(): string[] {
    const names = new Set<string>();
    const dbg = native.getDebugInfo?.();
    if (Array.isArray(dbg?.enabledPlugins)) {
        for (const p of dbg.enabledPlugins) if (p) names.add(String(p));
    }
    if (Array.isArray(dbg?.userplugins)) {
        for (const p of dbg.userplugins) if (p) names.add(String(p));
    }
    for (const c of commands.list()) {
        if (c?.plugin) names.add(String(c.plugin));
    }
    for (const entry of ui.list()) {
        if (entry?.owner) names.add(String(entry.owner));
    }
    for (const badge of badges.list()) {
        if (badge?.owner) names.add(String(badge.owner));
    }
    return Array.from(names).sort((a, b) => a.localeCompare(b));
}

async function checkForNewPlugins(): Promise<void> {
    if (!running || hasSeen) return;
    const current = collectCurrentPlugins();
    if (!current.length) return;

    const saved = (await dataStore.get<string[]>(KNOWN_KEY))
        ?? (await dataStore.get<string[]>(LEGACY_KEY));

    if (!running || hasSeen) return;

    if (!Array.isArray(saved) || saved.length === 0) {
        hasSeen = true;
        await dataStore.set(KNOWN_KEY, current);
        return;
    }

    const known = new Set(saved);
    newlyDiscovered = current.filter(name => !known.has(name));
    hasSeen = true;

    if (newlyDiscovered.length > 0) {
        const mergedKnown = Array.from(new Set([...saved, ...current])).sort((a, b) => a.localeCompare(b));
        const buildBody = (): Equicord.UiNode => ({
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: "New plugins have been added since your last visit. Enable any you'd like or continue to dismiss.", color: "muted" },
                { type: "notice", color: "info", text: "Equicord is Open Source Software. If you enjoy using it, consider supporting us at https://github.com/sponsors/thororen1234." },
                ...newlyDiscovered.map((name): Equicord.UiNode => {
                    const enabled = Boolean(Settings.plugins[name]?.enabled);
                    return {
                        type: "row",
                        gap: 8,
                        align: "center",
                        children: [
                            { type: "text", text: name, flexGrow: 1 },
                            { type: "button", id: `npm-${name}`, label: enabled ? "Disable" : "Enable", variant: enabled ? "secondary" : "primary", size: "small", action: `toggle:${name}` },
                        ],
                    };
                }),
            ],
        });
        const modal = ui.modals.open({
            title: `New Plugins and Settings (${newlyDiscovered.length})`,
            size: "md",
            body: buildBody(),
            footer: [
                { id: "npm-hide", label: "Don't show this again", variant: "secondary", action: "hide" },
                { id: "npm-continue", label: "Continue", variant: "primary", action: "continue" },
            ],
            onAction(action) {
                if (action === "hide") {
                    Settings.plugins.NewPluginsManager.enabled = false;
                    return;
                }
                if (action === "continue") {
                    void dataStore.set(KNOWN_KEY, mergedKnown);
                    modal.close();
                    return;
                }
                if (action.startsWith("toggle:")) {
                    const plugin = Settings.plugins[action.slice("toggle:".length)];
                    plugin.enabled = !plugin.enabled;
                    modal.update({ body: buildBody() });
                }
            },
        });
    } else {
        await dataStore.set(KNOWN_KEY, Array.from(new Set([...saved, ...current])).sort((a, b) => a.localeCompare(b)));
    }
}

definePlugin({
    name: "NewPluginsManager",
    description: "Utility that notifies you when new plugins are added to Equicord",
    tags: ["Utility"],
    authors: [Devs.Sqaaakoi],
    enabledByDefault: true,

    start() {
        running = true;
        hasSeen = false;
        newlyDiscovered = [];
        if (stores.me()?.id) {
            fallbackTimer = setTimeout(() => {
                fallbackTimer = undefined;
                void checkForNewPlugins();
            }, 1500);
        }
    },

    stop() {
        running = false;
        if (fallbackTimer !== undefined) {
            clearTimeout(fallbackTimer);
            fallbackTimer = undefined;
        }
        newlyDiscovered = [];
        hasSeen = false;
    },

    gateway: {
        READY() {
            if (fallbackTimer !== undefined) {
                clearTimeout(fallbackTimer);
                fallbackTimer = undefined;
            }
            void checkForNewPlugins();
        },
    },
});
