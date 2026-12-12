const { OptionType, definePlugin, definePluginSettings, gateway, stores, storage, native, ui, messages } = equicord;

const SOURCE_KEY = "preferredSource";

let removeUserAreaBtn: (() => void) | null = null;
let running = false;

function toggleButtonState() {
    const enabled = settings.store.toolboxManagement && settings.store.instantScreenshare;
    return {
        icon: "icons/ScreenStream.svg",
        active: enabled,
        color: enabled ? "positive" : "muted",
        tooltip: enabled ? "Instant Screenshare: Enabled (click to toggle)" : "Instant Screenshare: Disabled (click to toggle)",
    };
}

function refreshUserAreaButton() {
    if (running && removeUserAreaBtn) {
        ui.userArea.update("instant-screenshare-toggle", toggleButtonState());
    }
}

const settings = definePluginSettings({
    streamMedia: {
        type: OptionType.COMPONENT,
        description: "Media source to stream (resets to main screen if not found)",
        render(): Equicord.UiNode {
            const current = storage.get<string>(SOURCE_KEY, "screen:0");
            const presets = [
                { label: "Primary Display (screen:0)", value: "screen:0" },
                { label: "Secondary Display (screen:1)", value: "screen:1" },
                { label: "Active Window (window:0)", value: "window:0" },
                ...(settings.store.includeVideoDevices
                    ? [{ label: "Video Input / Capture Device (camera:0)", value: "camera:0" }]
                    : []),
            ];
            if (current && !presets.some(p => p.value === current)) {
                presets.push({ label: `Custom (${current})`, value: current });
            }
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Media source to stream", description: "Resets to main screen if not found" },
                    {
                        type: "select",
                        id: "source-preset",
                        value: presets.some(p => p.value === current) ? current : "screen:0",
                        options: presets,
                        action: "set-source",
                    },
                    {
                        type: "input",
                        id: "source-id",
                        value: current,
                        placeholder: "screen:0",
                        action: "set-source",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-source" && typeof value === "string") {
                storage.set(SOURCE_KEY, value.trim() || "screen:0");
            }
        },
    },
    includeVideoDevices: {
        type: OptionType.BOOLEAN,
        description: "Include video input devices (cameras, capture cards) in the source list",
        default: false,
    },
    autoMute: {
        type: OptionType.BOOLEAN,
        description: "Automatically mute your microphone when joining a voice channel",
        default: false,
    },
    autoDeafen: {
        type: OptionType.BOOLEAN,
        description: "Automatically deafen when joining a voice channel (also mutes you)",
        default: false,
    },
    instantScreenshare: {
        type: OptionType.BOOLEAN,
        description: "Enables automatic screenshare feature",
        default: true,
        onChange: refreshUserAreaButton,
    },
    keybindScreenshare: {
        type: OptionType.BOOLEAN,
        description: "Screenshare by keybind in discord keybind settings",
        restartNeeded: true,
        default: false,
    },
    focusDiscord: {
        type: OptionType.BOOLEAN,
        description: "Only start screenshare with keybind when Discord is focused",
        default: true,
    },
    toolboxManagement: {
        type: OptionType.BOOLEAN,
        description: "Enable/Disable Instant Screenshare",
        default: true,
        hidden: true,
        onChange: refreshUserAreaButton,
    },
});

let lastChannelId: string | null = null;
let hasStreamed = false;
let isStreaming = false;
let streamKey: string | null = null;

function triggerStreamCreate(guildId: string | null, channelId: string): void {
    const type = guildId ? "guild" : "call";
    gateway.send(18, {
        type,
        guild_id: guildId ?? null,
        channel_id: channelId,
        preferred_region: null,
    });
    hasStreamed = true;
}

function triggerStreamDelete(key: string): void {
    gateway.send(19, { stream_key: key });
    isStreaming = false;
    streamKey = null;
}

definePlugin({
    name: "InstantScreenshare",
    description: "Instantly screenshare when joining a voice channel with support for desktop sources, windows, and video input devices (cameras, capture cards)",
    tags: ["Media", "Voice"],
    authors: [
        { name: "HAHALOSAH", id: "903418691268513883" },
        { name: "thororen", id: "848339671629299742" },
        { name: "mja00", id: "108698087769260032" },
    ],
    settings,

    start() {
        running = true;
        lastChannelId = null;
        hasStreamed = false;
        isStreaming = false;
        streamKey = null;
        removeUserAreaBtn = ui.userArea.add("instant-screenshare-toggle", {
            ...toggleButtonState(),
            onClick() {
                settings.store.toolboxManagement = !settings.store.toolboxManagement;
                refreshUserAreaButton();
                native.showToast?.(
                    `Instant Screenshare ${settings.store.toolboxManagement ? "Enabled" : "Disabled"}`,
                    "success",
                );
            },
        });
    },

    stop() {
        running = false;
        removeUserAreaBtn?.();
        removeUserAreaBtn = null;
        lastChannelId = null;
        hasStreamed = false;
        isStreaming = false;
        streamKey = null;
    },

    gateway: {
        STREAM_CREATE(data: Record<string, any>) {
            const me = stores.me();
            if (typeof data?.stream_key === "string" && (!me?.id || data.stream_key.endsWith(`:${me.id}`))) {
                streamKey = data.stream_key;
                isStreaming = true;
            }
        },
        STREAM_DELETE(data: Record<string, any>) {
            const me = stores.me();
            if (
                typeof data?.stream_key === "string"
                && (data.stream_key === streamKey || (me?.id && data.stream_key.endsWith(`:${me.id}`)))
            ) {
                streamKey = null;
                isStreaming = false;
            }
        },
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const me = stores.me();
            if (!me?.id || data?.user_id !== me.id) return;

            const channelId: string | null = data.channel_id ?? null;
            const guildId: string | null = data.guild_id ?? null;

            if (!channelId) {
                lastChannelId = null;
                hasStreamed = false;
                isStreaming = false;
                streamKey = null;
                return;
            }

            if (channelId === lastChannelId && hasStreamed) return;
            lastChannelId = channelId;

            // Upstream skips Stage channels (channel type 13)
            const channel = stores.channel(channelId);
            if (channel?.type === 13) return;

            if (!settings.store.instantScreenshare || !settings.store.toolboxManagement) return;

            if (settings.store.autoDeafen && !data.self_deaf) {
                gateway.send(4, {
                    guild_id: guildId,
                    channel_id: channelId,
                    self_mute: true,
                    self_deaf: true,
                });
            } else if (settings.store.autoMute && !data.self_mute) {
                gateway.send(4, {
                    guild_id: guildId,
                    channel_id: channelId,
                    self_mute: true,
                    self_deaf: Boolean(data.self_deaf),
                });
            }

            if (isStreaming && streamKey && streamKey.endsWith(`:${me.id}`)) return;
            triggerStreamCreate(guildId, channelId);
            native.showToast?.("InstantScreenshare: started stream in voice channel");
        },
    },

    commands: [
        {
            name: "screenshare",
            description: "Toggle instant screenshare on or off in your current voice channel",
            usage: "/screenshare",
            execute(ctx) {
                const me = stores.me();
                const vs = me?.id ? stores.voiceState(String(me.id)) : undefined;
                const channelId = vs?.channel_id ? String(vs.channel_id) : lastChannelId;
                if (!channelId) {
                    messages.sendBotMessage(ctx.channelId, "InstantScreenshare: join a voice channel first.");
                    return { cancel: true };
                }
                const ch = stores.channel(channelId);
                if (ch?.type === 13) {
                    messages.sendBotMessage(ctx.channelId, "InstantScreenshare: cannot screenshare in a Stage channel.");
                    return { cancel: true };
                }
                if (isStreaming && streamKey) {
                    triggerStreamDelete(streamKey);
                    native.showToast?.("InstantScreenshare: stopped stream", "info");
                    return { cancel: true };
                }
                const guildId: string | null = vs?.guild_id ?? ch?.guild_id ?? null;
                triggerStreamCreate(guildId, channelId);
                native.showToast?.("InstantScreenshare: started stream in voice channel", "success");
                return { cancel: true };
            },
        },
    ],
});
