import { Route, type UserSettingsProtoUpdate, type VoiceStateUpdate } from "../shared/discord";

const { OptionType, RestAPI, actions, definePlugin, definePluginSettings, stores } = equicord;

type Status = "online" | "idle" | "dnd" | "invisible";

let savedStatus: Status | null;
let currentStatus: Status | undefined;

const settings = definePluginSettings({
    statusToSet: {
        type: OptionType.SELECT,
        description: "Status to set while in a voice channel.",
        options: [
            {
                label: "Online",
                value: "online",
            },
            {
                label: "Idle",
                value: "idle",
            },
            {
                label: "Do Not Disturb",
                value: "dnd",
                default: true,
            },
            {
                label: "Invisible",
                value: "invisible",
            },
        ],
    },
});

// PreloadedUserSettings.status (11) .status (1) .value (1), from the base64 protobuf.
function readStatus(proto: string) {
    let bytes: Uint8Array = Uint8Array.from(atob(proto), char => char.charCodeAt(0));
    for (const wanted of [11, 1, 1]) {
        let at = 0;
        let found: Uint8Array | undefined;
        const varint = () => {
            let value = 0;
            for (let shift = 0; at < bytes.length; shift += 7) {
                const byte = bytes[at++];
                value += (byte & 0x7f) * 2 ** shift;
                if (byte < 0x80) break;
            }
            return value;
        };
        while (!found && at < bytes.length) {
            const key = varint();
            const type = key % 8;
            if (type === 0) varint();
            else if (type === 1) at += 8;
            else if (type === 5) at += 4;
            else if (type !== 2) return;
            else {
                const length = varint();
                if (Math.floor(key / 8) === wanted) found = bytes.subarray(at, at + length);
                at += length;
            }
        }
        if (!found) return;
        bytes = found;
    }
    return new TextDecoder().decode(bytes) as Status;
}

// Phoenix's READY has no user_settings_proto, so the status comes from the API.
function fetchStatus() {
    RestAPI.get(Route.PreloadedUserSettings).then(res => currentStatus = readStatus(res.body.settings) ?? currentStatus, () => {});
}

function updateSetting(status: Status) {
    currentStatus = status;
    actions.setStatus(status);
}

function setStatus(preq: boolean, status: Status | undefined) {
    if (preq) {
        if (status !== settings.store.statusToSet) {
            savedStatus = status ?? null;
            updateSetting(settings.store.statusToSet);
        }
    } else if (savedStatus && savedStatus !== settings.store.statusToSet) {
        updateSetting(savedStatus);
        savedStatus = null;
    }
}

function update() {
    const userId = stores.currentUser()?.id;
    if (userId) setStatus(!!stores.voiceState(userId)?.channel_id, currentStatus);
}

definePlugin({
    name: "StatusWhileActive",
    description: "Automatically updates your online status when in a voice channel.",
    authors: [{ name: "smuki", id: "691517398523576331" }],
    tags: ["Activity", "Customisation", "Voice"],
    settings,
    start() {
        if (stores.currentUser()) fetchStatus();
    },
    gateway: {
        READY: fetchStatus,
        USER_SETTINGS_PROTO_UPDATE({ settings: { type, proto } }: UserSettingsProtoUpdate) {
            if (type === 1) currentStatus = readStatus(proto) ?? currentStatus;
        },
        VOICE_STATE_UPDATE(state: VoiceStateUpdate) {
            if (state.user_id === stores.currentUser()?.id) update();
        },
        VOICE_CHANNEL_STATUS_UPDATE: update,
    },
});
