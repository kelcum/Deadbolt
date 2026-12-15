import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    servers: {
        type: OptionType.BOOLEAN,
        description: "Hide typing in servers.",
        default: true,
    },
    directMessages: {
        type: OptionType.BOOLEAN,
        description: "Hide typing in direct messages.",
        default: true,
    },
});

definePlugin({
    name: "NoTypingIndicators",
    description: "Hide when other people are typing.",
    authors: [Devs.thororen],
    tags: ["Chat"],
    settings,
    gatewayBefore: {
        TYPING_START(data: { guild_id?: string | null; } | null | undefined) {
            if (!data) return;
            if (data.guild_id ? settings.store.servers : settings.store.directMessages) return false;
        },
    },
});
