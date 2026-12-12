const { definePlugin, messages, stores, native } = equicord;

const installedKeys: string[] = [];
let lastChannelId: string | undefined;
let lastGuildId: string | undefined;

function buildShortcuts(): Record<string, { value?: any; getter?: () => any; }> {
    return {
        me: { getter: () => stores.me() },
        meId: { getter: () => stores.me()?.id },
        channelId: { getter: () => lastChannelId },
        channel: { getter: () => (lastChannelId ? stores.channel(lastChannelId) : undefined) },
        guildId: { getter: () => lastGuildId },
        guild: { getter: () => (lastGuildId ? stores.guild(lastGuildId) : undefined) },
        messages: { getter: () => (lastChannelId ? stores.messages(lastChannelId) : []) },
        guilds: { getter: () => stores.guilds() },
        channels: { getter: () => stores.channels(lastGuildId) },
        friends: { getter: () => stores.friends() },
        blocked: { getter: () => stores.blocked() },
        status: { getter: () => stores.status() },
        openModal: { value: equicord.ui.modals.open },
        Stores: { value: stores },
        RestAPI: { value: equicord.RestAPI },
        Api: { value: equicord },
        UI: { value: equicord.ui },
        Gateway: { value: equicord.gateway },
        DataStore: { value: equicord.dataStore },
        Storage: { value: equicord.storage },
        Styles: { value: equicord.styles },
        Commands: { value: equicord.commands },
        Messages: { value: equicord.messages },
        Notices: { value: equicord.notices },
        Notifications: { value: equicord.notifications },
        Badges: { value: equicord.badges },
        Cloud: { value: equicord.cloud },
        Audio: { value: equicord.audio },
        Users: { value: equicord.users },
        Files: { value: equicord.files },
        UserSettings: { value: equicord.userSettings },
        Native: { value: native },
        debugInfo: { getter: () => native.getDebugInfo?.() },
        toggleDevTools: { value: () => native.toggleDevTools?.() },
    };
}

definePlugin({
    name: "ConsoleShortcuts",
    description: "Adds shorter Aliases for many things on the window. Run `shortcutList` for a list.",
    tags: ["Developers", "Console", "Shortcuts", "Utility"],
    authors: [{ name: "V", id: "343383572805058560" }],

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
        lastChannelId = undefined;
        lastGuildId = undefined;
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (typeof data?.channel_id === "string") lastChannelId = data.channel_id;
            if (typeof data?.guild_id === "string") lastGuildId = data.guild_id;
        },
    },

    onBeforeMessageSend(channelId) {
        if (channelId) {
            lastChannelId = channelId;
            const ch = stores.channel(channelId);
            if (typeof ch?.guild_id === "string") lastGuildId = ch.guild_id;
        }
    },

    commands: [
        {
            name: "shortcutlist",
            description: "List available Equicord console shortcuts and bridge runtime namespaces",
            usage: "/shortcutlist",
            execute(ctx) {
                const shortcuts = Object.keys(buildShortcuts()).sort().join(", ");
                const apis = Object.keys(equicord).sort().join(", ");
                messages.sendBotMessage(
                    ctx.channelId,
                    `Console shortcuts: ${shortcuts}\nEquicord runtime APIs: ${apis}`,
                );
                return { cancel: true };
            },
        },
    ],
});
