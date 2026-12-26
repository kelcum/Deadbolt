import * as Stores from "@api/Stores";
import { Devs } from "@utils/constants";
import { getDebugInfo, relaunch, toggleDevTools } from "@utils/native";
import definePlugin from "@utils/types";

const installedKeys: string[] = [];
const { ChannelStore, GuildStore, MessageStore, PresenceStore, RelationshipStore, SelectedChannelStore, UserStore } = Stores;

function selectedChannel() {
    const id = SelectedChannelStore.getChannelId();
    return id ? ChannelStore.getChannel(id) : undefined;
}

function buildShortcuts(): Record<string, { value?: any; getter?: () => any; }> {
    return {
        me: { getter: () => UserStore.getCurrentUser() },
        meId: { getter: () => UserStore.getCurrentUser()?.id },
        channelId: { getter: SelectedChannelStore.getChannelId },
        channel: { getter: selectedChannel },
        guildId: { getter: () => selectedChannel()?.guild_id },
        guild: { getter: () => {
            const guildId = selectedChannel()?.guild_id;
            return guildId ? GuildStore.getGuild(guildId) : undefined;
        } },
        messages: { getter: () => {
            const channelId = SelectedChannelStore.getChannelId();
            return channelId ? MessageStore.getMessages(channelId) : [];
        } },
        guilds: { getter: () => GuildStore.getGuilds() },
        channels: { getter: () => ChannelStore.getChannels(selectedChannel()?.guild_id) },
        friends: { getter: () => RelationshipStore.getFriends() },
        blocked: { getter: () => RelationshipStore.getBlocked() },
        status: { getter: () => PresenceStore.getStatus() },
        openModal: { value: equicord.ui.modals.open },
        Stores: { value: { ...equicord.stores, ...Stores } },
        findStore: { value: (name: string) => Object.hasOwn(Stores, name) ? Stores[name as keyof typeof Stores] : undefined },
        restart: { value: relaunch },
        RestAPI: { value: equicord.RestAPI },
        Api: { value: equicord },
        UI: { value: equicord.ui },
        Gateway: { value: equicord.gateway },
        DataStore: { value: equicord.dataStore },
        Settings: { value: equicord.Settings },
        PlainSettings: { getter: () => equicord.PlainSettings },
        SettingsStore: { value: equicord.SettingsStore },
        Storage: { value: equicord.storage },
        Styles: { value: equicord.styles },
        Commands: { value: equicord.commands },
        Messages: { value: equicord.messages },
        Notices: { value: equicord.notices },
        Notifications: { value: equicord.notifications },
        Badges: { value: equicord.badges },
        SettingsSync: { value: equicord.settingsSync },
        Audio: { value: equicord.audio },
        Users: { value: equicord.users },
        Files: { value: equicord.files },
        UserSettings: { value: equicord.userSettings },
        Native: { value: equicord.native },
        debugInfo: { getter: () => getDebugInfo?.() },
        toggleDevTools: { value: () => toggleDevTools?.() },
    };
}

definePlugin({
    name: "ConsoleShortcuts",
    description: "Adds shorter Aliases for many things on the window. Run `shortcutList` for a list.",
    tags: ["Developers", "Console", "Shortcuts", "Utility"],
    authors: [Devs.Ven],
    isVencord: true,

    start() {
        const g = globalThis as Record<string, any>;
        const shortcuts = buildShortcuts();
        const list: Record<string, any> = {};

        try {
            Object.defineProperty(g, "shortcutList", {
                value: list,
                configurable: true,
                enumerable: true,
                writable: true,
            });
            installedKeys.push("shortcutList");
        } catch {
            return;
        }

        for (const [key, def] of Object.entries(shortcuts)) {
            try {
                if (def.getter) {
                    const getter = def.getter;
                    Object.defineProperty(list, key, { get: getter, configurable: true, enumerable: true });
                    if (!(key in g)) {
                        Object.defineProperty(g, key, { get: getter, configurable: true, enumerable: true });
                        installedKeys.push(key);
                    }
                } else {
                    list[key] = def.value;
                    if (!(key in g)) {
                        Object.defineProperty(g, key, {
                            value: def.value,
                            configurable: true,
                            enumerable: true,
                            writable: true,
                        });
                        installedKeys.push(key);
                    }
                }
            } catch {
                // Skip non-configurable globals
            }
        }
    },

    stop() {
        const g = globalThis as Record<string, any>;
        while (installedKeys.length) {
            const key = installedKeys.pop()!;
            try {
                delete g[key];
            } catch {
                // ignore
            }
        }
    },
});
