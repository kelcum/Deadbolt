const { definePlugin, dataStore, commands, notices, messages, native, ui, badges, stores } = equicord;

const KNOWN_KEY = "NewPluginsManager_knownPlugins";
const LEGACY_KEY = "NewPluginsManager_KnownPlugins";

let newlyDiscovered: string[] = [];
let hasSeen = false;
let noticeId: string | null = null;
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
        const preview = newlyDiscovered.slice(0, 5).join(", ")
            + (newlyDiscovered.length > 5 ? ` (+${newlyDiscovered.length - 5} more)` : "");
        const mergedKnown = Array.from(new Set([...saved, ...current])).sort((a, b) => a.localeCompare(b));
        noticeId = notices.show({
            type: "INFO",
            message: `${newlyDiscovered.length} new Equicord plugin${newlyDiscovered.length === 1 ? "" : "s"} detected: ${preview}`,
            buttonText: "View & Continue",
            onOkClick() {
                ui.modals.alert(
                    `New Plugins (${newlyDiscovered.length})`,
                    `New plugins detected since your last visit:\n\n${newlyDiscovered.map(p => `• ${p}`).join("\n")}`,
                );
                void dataStore.set(KNOWN_KEY, mergedKnown);
                noticeId = null;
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
    authors: [{ name: "Sqaaakoi", id: "259558259491340288" }],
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
        if (noticeId) {
            notices.dismiss(noticeId);
            noticeId = null;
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

    commands: [
        {
            name: "newplugins",
            description: "Show plugins newly detected since your previous session",
            usage: "/newplugins",
            execute(ctx) {
                messages.sendBotMessage(
                    ctx.channelId,
                    newlyDiscovered.length
                        ? `Newly discovered plugins (${newlyDiscovered.length}): ${newlyDiscovered.join(", ")}`
                        : "No new plugins since last launch.",
                );
                return { cancel: true };
            },
        },
    ],
});
