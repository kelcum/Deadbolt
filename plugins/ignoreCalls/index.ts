import { Route, type PrivateCall, type Ready } from "../shared/discord";
import { ids } from "../shared/text";

const { OptionType, RestAPI, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    permanentlyIgnoredUsers: {
        type: OptionType.STRING,
        description: "DM or group DM channel IDs to ignore calls from, comma separated",
        default: "",
    },
});

let self: string | undefined;

function ignore(call: PrivateCall) {
    const ignored = ids(settings.store.permanentlyIgnoredUsers);
    if (self && call.ringing?.includes(self) && ignored.includes(call.channel_id)) return { ...call, ringing: call.ringing.filter(id => id !== self) };
}

definePlugin({
    name: "IgnoreCalls",
    description: "Allows you to ignore calls from specific users or dm groups.",
    authors: [
        { name: "TheArmagan", id: "707309693449535599" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Voice"],
    settings,
    start() {
        RestAPI.get(Route.CurrentUser).then(res => self ??= res.body.id, () => {});
    },
    gateway: {
        READY(data: Ready) {
            self = data.user.id;
        },
    },
    gatewayBefore: {
        CALL_CREATE: ignore,
        CALL_UPDATE: ignore,
    },
});
