import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const settings = definePluginSettings({
    days: {
        type: OptionType.SLIDER,
        description: "Mark accounts younger than this many days.",
        markers: [1, 7, 14, 30, 60, 90],
        default: 30,
        stickToMarkers: false,
        onChange: () => { refreshMessageDecorations(); },
    },
    onlyDMs: {
        type: OptionType.BOOLEAN,
        description: "Only mark people in DMs and group DMs.",
        default: false,
        onChange: () => { refreshMessageDecorations(); },
    }
});

definePlugin({
    name: "NewAccountWarning",
    description: "Tags messages from Discord accounts that were created recently, a common sign of spam and scam accounts.",
    tags: ["Utility", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    renderMessageDecoration({ message, channel }) {
        const { author } = message;
        if (!author || author.bot || message.webhook_id || author.id === UserStore.getCurrentUser()?.id) return null;
        if (settings.store.onlyDMs && channel?.guild_id) return null;
        const created = timestampFromSnowflake(author.id);
        if (Date.now() - created > settings.store.days * 86_400_000) return null;
        return { type: "badge", text: `New account, ${fromNow(created)}`, color: "warn" };
    },
});
