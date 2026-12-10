const { OptionType, definePlugin, definePluginSettings, ui, stores, gateway, native } = equicord;

const settings = definePluginSettings({
    title1: {
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Appearance" };
        },
    },
    uncollapseSettingsByDefault: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Automatically uncollapse voice settings by default",
    },
    title2: {
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Settings to show" };
        },
    },
    outputVolume: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an output volume slider",
    },
    inputVolume: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an input volume slider",
    },
    outputDevice: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an output device selector",
    },
    inputDevice: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an input device selector",
    },
    camera: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show a camera selector",
    },
    title3: {
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Headers to show" };
        },
    },
    showOutputVolumeHeader: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show header above output volume slider",
    },
    showInputVolumeHeader: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show header above input volume slider",
    },
    showOutputDeviceHeader: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show header above output device selector",
    },
    showInputDeviceHeader: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show header above input device selector",
    },
    showVideoDeviceHeader: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show header above camera selector",
    },
});

let removeSlot: (() => void) | null = null;

function syncVoiceSlotState(): void {
    const me = stores.me();
    const vs = me?.id ? stores.voiceState(me.id) : undefined;
    const inVoice = Boolean(vs?.channel_id);
    const muted = Boolean(vs?.self_mute);
    const chName = inVoice ? (stores.channel(String(vs?.channel_id))?.name || String(vs?.channel_id)) : "";
    ui.userArea.update("vc-panel-settings", {
        tooltip: inVoice ? `Voice Panel Settings — ${chName}` : "Voice Panel Settings",
        active: inVoice,
        color: muted ? "danger" : inVoice ? "positive" : "default",
    });
}

definePlugin({
    name: "VCPanelSettings",
    description: "Control voice settings right from the voice panel",
    tags: ["Utility", "Voice"],
    authors: [{ name: "nin0dev", id: "1395533040914141235" }],
    settings,

    start() {
        removeSlot = ui.userArea.add("vc-panel-settings", {
            icon: "icons/Settings.svg",
            label: "Voice Panel Settings",
            tooltip: "Voice Panel Settings",
            onClick() {
                const me = stores.me();
                const vs = me?.id ? stores.voiceState(me.id) : undefined;
                const enabledControls = [
                    settings.store.outputVolume && "Output Volume",
                    settings.store.inputVolume && "Input Volume",
                    settings.store.outputDevice && "Output Device",
                    settings.store.inputDevice && "Input Device",
                    settings.store.camera && "Camera",
                ].filter(Boolean) as string[];
                const controlsText = enabledControls.length ? enabledControls.join(", ") : "None";
                if (vs?.channel_id) {
                    const ch = stores.channel(String(vs.channel_id));
                    const chName = ch?.name || vs.channel_id;
                    const muted = Boolean(vs.self_mute);
                    const deafened = Boolean(vs.self_deaf);
                    ui.modals.confirm({
                        title: "Voice Panel Settings",
                        body: [
                            `Connected: ${chName}`,
                            `Mic: ${muted ? "Muted" : "Unmuted"} | Audio: ${deafened ? "Deafened" : "Active"}`,
                            `Visible controls: ${controlsText}`,
                            `Uncollapse by default: ${settings.store.uncollapseSettingsByDefault ? "Yes" : "No"}`,
                        ].join("\n"),
                        confirmText: muted ? "Unmute Mic" : "Mute Mic",
                        onConfirm() {
                            gateway.send(4, {
                                guild_id: vs.guild_id ?? null,
                                channel_id: vs.channel_id,
                                self_mute: !muted,
                                self_deaf: muted ? false : deafened,
                            });
                            native.showToast?.(`VCPanelSettings: ${muted ? "unmuted" : "muted"} microphone.`, "success");
                        },
                    });
                    return;
                }
                ui.modals.confirm({
                    title: "Voice Panel Settings",
                    body: [
                        "Status: Not connected to a voice channel",
                        `Visible controls: ${controlsText}`,
                        `Uncollapse by default: ${settings.store.uncollapseSettingsByDefault ? "Yes" : "No"}`,
                    ].join("\n"),
                    confirmText: settings.store.uncollapseSettingsByDefault ? "Collapse by Default" : "Uncollapse by Default",
                    onConfirm() {
                        settings.store.uncollapseSettingsByDefault = !settings.store.uncollapseSettingsByDefault;
                        native.showToast?.(
                            `VCPanelSettings: uncollapse by default ${settings.store.uncollapseSettingsByDefault ? "enabled" : "disabled"}.`,
                            "info",
                        );
                    },
                });
            },
        });
        syncVoiceSlotState();
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    gateway: {
        READY() {
            syncVoiceSlotState();
        },
        VOICE_STATE_UPDATE(vs: Record<string, any>) {
            const me = stores.me();
            if (me?.id && vs?.user_id === me.id) syncVoiceSlotState();
        },
    },
});
