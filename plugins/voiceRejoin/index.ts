import { ChannelType, type PrivateCall, type VoiceStateUpdate } from "../shared/discord";

const { OptionType, actions, definePlugin, definePluginSettings, storage, stores } = equicord;

const DATASTORE_KEY = "VCLastVoiceChannel";
const DATASTORE_SESSION_KEY = "VCLastVoiceChannelSession";

const settings = definePluginSettings({
    rejoinDelay: {
        type: OptionType.SLIDER,
        description: "Set Delay before rejoining voice channel.",
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 2,
    },
    rejoinTimeout: {
        type: OptionType.SLIDER,
        description: "Don't attempt to rejoin after this many seconds have passed since disconnecting.",
        markers: Array.from({ length: 24 }, (_, i) => (i + 1) * 5),
        default: 30,
    },
    preventReconnectIfCallEnded: {
        type: OptionType.SELECT,
        description: "Do not reconnect if the call has ended or the voice channel is empty or does not exist.",
        options: [
            { label: "None", value: "none", default: false },
            { label: "DMs only", value: "dms", default: false },
            { label: "Servers only", value: "servers", default: false },
            { label: "DMs and Servers", value: "both", default: true },
        ],
    },
    applyOnlyToDms: {
        type: OptionType.BOOLEAN,
        description: "Only apply to DMs.",
        default: false,
    },
});

// Phoenix's state copy does not take the voice states of a call from CALL_CREATE.
const calls = new Map<string, string[]>();

interface Saved {
    guildId: string | null;
    channelId: string;
    sessionId: string | null;
    timestamp: number;
}

definePlugin({
    name: "VoiceRejoin",
    description: "Rejoins DM/Server call automatically when restarting Discord.",
    authors: [
        { name: "omaw", id: "1155026301791514655" },
        { name: "Key", id: "1230319937155760131" },
    ],
    tags: ["Servers", "Utility", "Voice"],
    settings,
    gateway: {
        CALL_CREATE(call: PrivateCall) {
            calls.set(call.channel_id, (call.voice_states ?? []).map(vs => vs.user_id));
        },
        CALL_DELETE(call: PrivateCall) {
            calls.delete(call.channel_id);
        },
        VOICE_STATE_UPDATE(state: VoiceStateUpdate) {
            if (state.user_id !== stores.currentUser()?.id) return;
            if (state.channel_id) {
                storage.set(DATASTORE_KEY, { guildId: state.guild_id ?? null, channelId: state.channel_id, sessionId: state.session_id ?? null, timestamp: Date.now() });
                storage.set(DATASTORE_SESSION_KEY, true);
            } else {
                storage.set(DATASTORE_SESSION_KEY, false);
            }
        },
        READY() {
            if (storage.get(DATASTORE_SESSION_KEY) === false) {
                storage.delete(DATASTORE_KEY);
                return;
            }

            setTimeout(async () => {
                const saved = storage.get<Saved | undefined>(DATASTORE_KEY);
                if (!saved?.channelId) return;

                let channel = stores.channel(saved.channelId);
                for (let i = 0; i < 20 && !channel; i++) {
                    await new Promise(resolve => setTimeout(resolve, 250));
                    channel = stores.channel(saved.channelId);
                }
                // A guild Phoenix loads after READY reaches equicord.stores without its channels.
                if (!channel && (!saved.guildId || stores.channels(saved.guildId).length)) return storage.set(DATASTORE_SESSION_KEY, false);

                const myUserId = stores.currentUser()?.id;
                if (!myUserId) return;

                const isDM = channel ? channel.type === ChannelType.Dm || channel.type === ChannelType.GroupDm : !saved.guildId;
                const preventionMode = settings.store.preventReconnectIfCallEnded;

                if (saved.timestamp && Date.now() - saved.timestamp > settings.store.rejoinTimeout * 1000) return storage.set(DATASTORE_SESSION_KEY, false);
                if (settings.store.applyOnlyToDms && !isDM) return storage.set(DATASTORE_SESSION_KEY, false);

                const shouldPrevent = preventionMode === "both" || preventionMode === "dms" && isDM || preventionMode === "servers" && !isDM;
                if (shouldPrevent && ![...stores.voiceStates(saved.channelId).map(vs => vs.user_id), ...calls.get(saved.channelId) ?? []].some(id => id !== myUserId)) return storage.set(DATASTORE_SESSION_KEY, false);

                // The voice state of the session that was closed stays until Discord times it out.
                const myVoiceState = stores.voiceState(myUserId);
                if (myVoiceState?.channel_id && myVoiceState.session_id !== saved.sessionId) return storage.set(DATASTORE_SESSION_KEY, false);

                actions.joinVoiceChannel(saved.channelId);
                storage.set(DATASTORE_SESSION_KEY, true);
            }, settings.store.rejoinDelay * 1000);
        },
    },
});
