import type { MessageUpdate } from "../shared/discord";
import { ids } from "../shared/text";

const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    mutedUserIds: {
        type: OptionType.STRING,
        description: "Comma-separated Discord user IDs to silence pings and server badges.",
        default: "",
    },
});

function silence(message: MessageUpdate) {
    const muted = ids(settings.store.mutedUserIds);
    if (message.author && muted.includes(message.author.id)) return { ...message, mention_everyone: false, mention_roles: [], mentions: [] };
}

definePlugin({
    name: "SilenceUsers",
    description: "Silences @mention pings and server badge counts from specific users. Regular messages and DMs are untouched.",
    authors: [{ name: "DKA", id: "119386840624005121" }],
    tags: ["Notifications"],
    settings,
    gatewayBefore: {
        MESSAGE_CREATE: silence,
        MESSAGE_UPDATE: silence,
    },
});
