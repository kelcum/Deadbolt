import { MessageFlags } from "../shared/discord";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    silent: {
        type: OptionType.BOOLEAN,
        description: "Send messages as silent messages",
        default: false,
    },
    persistState: {
        type: OptionType.SELECT,
        description: "How to persist the silent message toggle state",
        options: [
            { label: "Don't persist (reset on restart)", value: "none", default: true },
            { label: "Persist between restarts", value: "restarts" },
        ],
        onChange(newValue: string) {
            if (newValue === "none") settings.store.silent = false;
        },
    },
    autoDisable: {
        type: OptionType.BOOLEAN,
        description: "Automatically disable the silent message toggle again after sending one",
        default: true,
    },
});

definePlugin({
    name: "SilentMessageToggle",
    description: "Adds a setting to toggle sending a silent message.",
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "CatNoir", id: "260371016348336128" },
        { name: "Z1xus", id: "377450600797044746" },
    ],
    tags: ["Chat", "Utility"],
    settings,
    start() {
        if (settings.store.persistState !== "restarts") settings.store.silent = false;
    },
    chatBarButton: {
        icon: "BellSlash",
        tooltip: "Toggle Silent Message",
        onClick() {
            settings.store.silent = !settings.store.silent;
        },
        isActive: () => settings.store.silent,
    },
    onBeforeMessageSend(_, msg) {
        if (!settings.store.silent) return;
        if (settings.store.autoDisable) {
            settings.store.silent = false;
            equicord.chatBar.refresh();
        }
        msg.flags |= MessageFlags.SuppressNotifications;
    },
});
