import { MessageType, type Message } from "../shared/discord";
import { ids } from "../shared/text";

const { OptionType, definePlugin, definePluginSettings, native, log } = equicord;

const settings = definePluginSettings({
    users: {
        type: OptionType.STRING,
        description: "Comma separated list of user ids to get message toasts for",
        default: "",
    },
});

definePlugin({
    name: "MessageNotifier",
    description: "Get toasts for when chosen users send a message",
    authors: [
        { name: "cassie", id: "280411966126948353" },
        { name: "mochie", id: "1043599230247374869" },
    ],
    tags: ["Chat", "Notifications"],
    settings,
    start() {
        if (!native.showToast) log.warn("not supported on this Discord build");
    },
    gateway: {
        MESSAGE_CREATE(message: Message) {
            if (message.type !== MessageType.Default || !ids(settings.store.users).includes(message.author.id)) return;
            native.showToast?.(`${message.author.global_name ?? message.author.username} sent a message`);
        },
    },
});
