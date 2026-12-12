const { definePlugin, dataStore, stores, messages, native, notices } = equicord;

const STORE_KEY = "KeepCurrentChannel_previousData";
const CHANNEL_ACTIVITY_RE = /^\/channels\/(\d+)\/(?:messages(?:\/\d+\/ack)?|typing)(?:\?|$)/;

interface SavedLocation {
    guildId: string | null;
    channelId: string;
    savedAt: number;
}

let lastLocation: SavedLocation | null = null;
let activeNoticeId: string | null = null;
let loadPromise: Promise<void> | null = null;
let restoredThisSession = false;

function showRestoreNotice(): void {
    if (!lastLocation?.channelId || restoredThisSession) return;
    const target = lastLocation;
    const ch = stores.channel(target.channelId);
    if (!ch && target.guildId !== "@favorites") return;
    restoredThisSession = true;
    const label = ch?.name ? `#${ch.name}` : (target.guildId === "@favorites" ? "Favorites" : target.channelId);
    const jumpUrl = ch
        ? `discord://-/channels/${target.guildId || "@me"}/${target.channelId}`
        : `discord://-/channels/@favorites`;
    native.showToast?.(`KeepCurrentChannel: last channel was ${label}`);
    if (activeNoticeId) notices.dismiss(activeNoticeId);
    activeNoticeId = notices.show({
        type: "GENERIC",
        message: `KeepCurrentChannel: return to your previous channel (${label})`,
        buttonText: "Jump",
        onOkClick() {
            native.openExternal?.(jumpUrl);
            if (activeNoticeId) {
                notices.dismiss(activeNoticeId);
                activeNoticeId = null;
            }
        },
    });
}

function rememberLocation(channelId: string): void {
    if (!channelId) return;
    if (lastLocation?.channelId === channelId) return;
    const ch = stores.channel(channelId);
    lastLocation = {
        guildId: ch?.guild_id ?? null,
        channelId,
        savedAt: Date.now(),
    };
    void dataStore.set(STORE_KEY, lastLocation);
}

definePlugin({
    name: "KeepCurrentChannel",
    description: "Attempt to navigate to the channel you were in before switching accounts or loading Discord.",
    tags: ["Utility", "Organisation"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],

    start() {
        restoredThisSession = false;
        loadPromise = dataStore.get<SavedLocation>(STORE_KEY).then(saved => {
            if (saved && typeof saved.channelId === "string" && !lastLocation) {
                lastLocation = saved;
            }
            if (stores.me()?.id) showRestoreNotice();
        });
        return loadPromise;
    },

    stop() {
        if (activeNoticeId) {
            notices.dismiss(activeNoticeId);
            activeNoticeId = null;
        }
        lastLocation = null;
        loadPromise = null;
        restoredThisSession = false;
    },

    onBeforeMessageSend(channelId: string) {
        if (channelId) rememberLocation(channelId);
    },

    onBeforeRestRequest(req) {
        if (req.method !== "GET" && req.method !== "POST") return;
        const m = CHANNEL_ACTIVITY_RE.exec(req.url);
        if (m?.[1]) rememberLocation(m[1]);
    },

    gateway: {
        async READY() {
            if (loadPromise) await loadPromise;
            restoredThisSession = false;
            showRestoreNotice();
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const me = stores.me();
            if (me?.id && data?.author?.id === me.id && typeof data?.channel_id === "string") {
                rememberLocation(data.channel_id);
            }
        },
        CHANNEL_DELETE(data: Record<string, any>) {
            if (data?.id && lastLocation?.channelId === String(data.id)) {
                lastLocation = null;
                void dataStore.del(STORE_KEY);
            }
        },
        GUILD_DELETE(data: Record<string, any>) {
            if (data?.id && !data?.unavailable && lastLocation?.guildId === String(data.id)) {
                lastLocation = null;
                void dataStore.del(STORE_KEY);
            }
        },
    },

    commands: [
        {
            name: "lastchannel",
            description: "Show or copy the link to your last remembered channel",
            usage: "/lastchannel",
            execute(ctx) {
                if (!lastLocation?.channelId) {
                    messages.sendBotMessage(ctx.channelId, "KeepCurrentChannel: no previous channel recorded yet.");
                    return { cancel: true };
                }
                const url = `https://discord.com/channels/${lastLocation.guildId || "@me"}/${lastLocation.channelId}`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Last remembered channel: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
