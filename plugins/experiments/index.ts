const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

let removeSlot: (() => void) | null = null;

function syncDevMenuButton(enabled: boolean): void {
    removeSlot?.();
    removeSlot = null;
    if (!enabled) return;

    removeSlot = ui.headerBar.add("experiments-dev-menu", {
        icon: "icons/Beaker.svg",
        label: "Developer Menu",
        tooltip: "Developer Menu",
        onClick(event) {
            const me = stores.me();
            const flags = Number(me?.flags ?? 0);
            const hasStaffFlag = (flags & 1) !== 0;
            const debug = native.getDebugInfo?.();
            const lines = [
                `User: ${me?.username || "unknown"} (${me?.id || "n/a"})`,
                `Staff Flag (bit 0): ${hasStaffFlag ? "enabled" : "disabled"} (flags=${flags})`,
                `Cached: ${stores.guilds().length} guild(s), ${stores.channels().length} channel(s), ${stores.friends().length} friend(s)`,
            ];
            if (event.guildId || event.channelId) {
                lines.push(`Context: guild=${event.guildId || "@me"}, channel=${event.channelId || "n/a"}`);
            }
            if (debug) {
                lines.push(
                    `Equicord ${debug.equicordVersion} (${debug.gitHash}) — ${debug.os}/${debug.arch}`,
                    `Plugins: ${debug.enabledCount}/${debug.totalPlugins} enabled, ${debug.commandCount} commands`,
                );
            }
            const report = lines.join("\n");
            ui.modals.confirm({
                title: "Experiments — Developer Menu",
                body: report,
                confirmText: "Copy Debug Info",
                onConfirm() {
                    native.copyToClipboard?.(debug?.summary || report);
                    native.showToast?.("Experiments: copied developer debug info", "success");
                },
            });
        },
    });
}

const settings = definePluginSettings({
    toolbarDevMenu: {
        type: OptionType.BOOLEAN,
        description: "Change the Help (?) toolbar button (top right in chat) to Discord's developer menu",
        default: false,
        restartNeeded: true,
        onChange: syncDevMenuButton,
    },
});

definePlugin({
    name: "Experiments",
    description: "Enable Access to Experiments & other dev-only features in Discord!",
    tags: ["Developers", "Utility"],
    authors: [
        { name: "Megumin", id: "545581357812678656" },
        { name: "V", id: "343383572805058560" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "BanTheNons", id: "460478012794863637" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    settings,

    start() {
        syncDevMenuButton(Boolean(settings.store.toolbarDevMenu));
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!data?.user || typeof data.user !== "object") return;
            const flags = Number(data.user.flags ?? 0);
            if ((flags & 1) === 0) {
                data.user.flags = flags | 1;
                return data;
            }
        },
        USER_UPDATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            const me = stores.me();
            if (me?.id && data.id && data.id !== me.id) return;
            const flags = Number(data.flags ?? 0);
            if ((flags & 1) === 0) {
                data.flags = flags | 1;
                return data;
            }
        },
    },
});
