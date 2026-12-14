const { OptionType, definePlugin, definePluginSettings, ui, notifications, styles, settingsSync, commands, native } = equicord;

const settings = definePluginSettings({
    showPluginMenu: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show the plugins menu in the toolbox",
        onChange(value) {
            ui.headerBar.update("equicord-toolbox", { showPluginMenu: value });
        },
    },
});

let removeBtn: (() => void) | null = null;

function buildToolboxSummary(): string {
    const sections: string[] = [];

    const notifLog = notifications.getLog();
    sections.push(`Notifications: ${notifLog.length} logged${notifLog[0] ? ` (latest: ${notifLog[0].title || notifLog[0].body})` : ""}`);

    const themes = styles.listThemes();
    const quickCssLen = styles.getQuickCss().trim().length;
    const pluginStyles = styles.list().filter(s => s.enabled).length;
    sections.push(`Themes: ${themes.length} file(s), QuickCSS ${quickCssLen > 0 ? `${quickCssLen} chars` : "empty"}, ${pluginStyles} plugin stylesheet(s)`);

    const cloudState = settingsSync.status();
    sections.push(`Cloud Sync: ${cloudState.authenticated ? (cloudState.settingsSync ? `enabled (${cloudState.direction})` : "signed in, sync off") : "not signed in"}`);

    if (settings.store.showPluginMenu) {
        const debug = native.getDebugInfo?.();
        if (debug) {
            sections.push(`Plugins: ${debug.enabledCount}/${debug.totalPlugins} enabled, ${commands.list().length} slash command(s)`);
        } else {
            sections.push(`Commands: ${commands.list().length} active`);
        }
    }

    const counts = ui.counts();
    const slotLines = Object.entries(counts)
        .filter(([, n]) => n > 0)
        .map(([slot, n]) => `  • ${slot}: ${n}`);
    if (slotLines.length) {
        sections.push(`Active UI extension slots:\n${slotLines.join("\n")}`);
    }

    return sections.join("\n");
}

definePlugin({
    name: "EquicordToolbox",
    description: "Adds a button next to the inbox button in the channel header that houses Equicord quick actions",
    tags: ["Voice", "Accessibility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "AutumnVN", id: "393694671383166998" },
    ],
    settings,

    start() {
        removeBtn = ui.headerBar.add("equicord-toolbox", {
            priority: 1337,
            icon: "icons/Wrench.svg",
            label: "Equicord Toolbox",
            tooltip: "Equicord Toolbox",
            showPluginMenu: settings.store.showPluginMenu,
            onClick() {
                const summary = buildToolboxSummary();
                const notifLog = notifications.getLog();
                if (notifLog.length > 0) {
                    const latest = notifLog.slice(0, 5).map(n => `• ${n.title ? `${n.title}: ` : ""}${n.body}`).join("\n");
                    ui.modals.confirm({
                        title: "Equicord Toolbox",
                        body: `${summary}\n\nRecent Notifications:\n${latest}`,
                        confirmText: "Clear Notification Log",
                        onConfirm() {
                            notifications.clear();
                            native.showToast?.("Equicord Toolbox: cleared notification log.", "info");
                        },
                    });
                } else {
                    ui.modals.confirm({
                        title: "Equicord Toolbox",
                        body: summary,
                        confirmText: "Copy Summary",
                        onConfirm() {
                            native.copyToClipboard?.(summary);
                            native.showToast?.("Equicord Toolbox: copied summary to clipboard.", "success");
                        },
                    });
                }
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
