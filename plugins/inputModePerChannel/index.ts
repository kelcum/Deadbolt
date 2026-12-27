import { definePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore, VoiceStateStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { selfVoiceState, setInputMode } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getVoiceSettings, type InputMode } from "@utils/voiceSettings";

const MODES: { label: string; value: InputMode; }[] = [
    { label: "Voice Activity", value: "VOICE_ACTIVITY" },
    { label: "Push to Talk", value: "PUSH_TO_TALK" },
];

const settings = definePluginSettings({
    callMode: {
        type: OptionType.SELECT,
        description: "Input mode for calls in DMs and group chats.",
        options: [
            { label: "Leave as is", value: "", default: true },
            ...MODES,
        ],
    },
}).withPrivateSettings<{
    rules?: Record<string, InputMode>;
    previous?: InputMode;
    applied?: InputMode;
}>();

let current: string | null = null;
let running = false;
let queue = Promise.resolve();
let retry: ReturnType<typeof setTimeout> | undefined;

function targetFor(channelId: string | null): InputMode | undefined {
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    if (!channel) return;
    const rules = settings.store.rules ?? {};
    if (channel.guild_id) return rules[channel.id] ?? rules[channel.guild_id];
    return MODES.find(m => m.value === settings.store.callMode)?.value;
}

function restore() {
    const { previous, applied } = settings.store;
    if (!applied || !selfVoiceState?.()) return;
    if (previous && previous !== applied) setInputMode?.(previous);
    settings.store.previous = undefined;
    settings.store.applied = undefined;
}

async function update() {
    if (!running) return;
    if (!selfVoiceState?.()) {
        clearTimeout(retry);
        retry = setTimeout(apply, 5000);
        return;
    }
    if (!targetFor(current)) return restore();
    if (!settings.store.applied) {
        const mode = (await getVoiceSettings())?.inputMode;
        if (!mode || !running) return;
        settings.store.previous = mode;
    }
    const target = targetFor(current);
    if (!target) {
        if (!settings.store.applied) settings.store.previous = undefined;
        return restore();
    }
    if (setInputMode?.(target)) settings.store.applied = target;
}

function apply() {
    queue = queue.then(update).catch(error => log.error("Could not change the input mode.", error));
}

function select(channelId: string | null) {
    if (channelId === current) return;
    current = channelId;
    apply();
}

function setRule(id: string, mode: InputMode | undefined) {
    const rules = { ...settings.store.rules };
    if (mode) rules[id] = mode;
    else delete rules[id];
    settings.store.rules = rules;
    apply();
}

function inputModeMenu(id: string, label: string) {
    const picked = settings.store.rules?.[id];
    return {
        id: "vc-input-mode-per-channel",
        label,
        children: [
            { id: "vc-input-mode-per-channel-default", label: "Use My Default", radio: true, checked: !picked, onClick: () => setRule(id, undefined) },
            ...MODES.map(m => ({
                id: `vc-input-mode-per-channel-${m.value}`,
                label: m.label,
                radio: true,
                checked: picked === m.value,
                onClick: () => setRule(id, m.value),
            })),
        ],
    };
}

definePlugin({
    name: "InputModePerChannel",
    description: "Switches between push to talk and voice activity on its own when you join a voice channel, server or call you picked a mode for. Right click a voice channel or server to choose.",
    tags: ["Voice"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "channel-context"(children, { channelId }) {
            const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
            if (channel?.type !== 2 && channel?.type !== 13) return;
            children.push(inputModeMenu(channel.id, "Input Mode Here"));
        },
        "guild-context"(children, { guildId }) {
            if (guildId) children.push(inputModeMenu(guildId, "Input Mode in Server"));
        },
    },

    gatewaySend: {
        VOICE_STATE_UPDATE({ channel_id }: { channel_id: string | null; }) {
            select(channel_id);
        },
    },

    gateway: {
        VOICE_STATE_UPDATE({ user_id, channel_id }: { user_id: string; channel_id: string | null; }) {
            if (current && user_id === UserStore.getCurrentUser()?.id) select(channel_id);
        },
    },

    start() {
        running = true;
        const me = UserStore.getCurrentUser();
        current = me ? VoiceStateStore.getVoiceStateForUser(String(me.id))?.channel_id ?? null : null;
        apply();
    },

    stop() {
        running = false;
        clearTimeout(retry);
        current = null;
        restore();
    },
});
