import { addHeaderBarButton, updateHeaderBarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore } from "@api/Stores";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const ID = "quiet-dm-collapse";

const settings = definePluginSettings({
    days: {
        type: OptionType.SLIDER,
        description: "Fold DMs with no messages for this many days.",
        markers: [7, 14, 30, 60, 90, 180],
        default: 30,
        stickToMarkers: true,
        onChange: () => refresh(),
    },
    expanded: {
        type: OptionType.BOOLEAN,
        description: "Show the folded DMs.",
        default: false,
        hidden: true,
    },
});

let removeButton: (() => void) | undefined;
let active = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let interval: ReturnType<typeof setInterval> | undefined;

function quietIds(): string[] {
    const cutoff = Date.now() - settings.store.days * 86_400_000;
    const selected = equicord.stores.activeChannelId();
    const unread = new Set(equicord.stores.unreadChannels().map(ack => ack.channel_id));
    return ChannelStore.getChannels()
        .filter(({ id, type, last_message_id }) => (type === 1 || type === 3) && id !== selected && !unread.has(id)
            && (!last_message_id || timestampFromSnowflake(last_message_id) < cutoff))
        .map(({ id }) => id);
}

function refresh() {
    if (!active) return;
    const quiet = quietIds();
    const { expanded } = settings.store;
    if (quiet.length && !expanded) {
        registerStyle(ID, quiet.map(id => `#dm-wrap[data-native-key="${id}"], #dm-row-frame[data-native-key="${id}"] { display: none !important; }`).join("\n"));
    } else unregisterStyle(ID);

    if (!quiet.length) {
        removeButton?.();
        removeButton = undefined;
        return;
    }
    const button = {
        icon: expanded ? "icons/ChevronSmallUp.svg" : "icons/ChevronSmallDown.svg",
        tooltip: expanded ? `Fold ${quiet.length} quiet DMs` : `Show ${quiet.length} quiet DMs`,
    };
    if (removeButton) updateHeaderBarButton(ID, button);
    else removeButton = addHeaderBarButton(ID, {
        ...button,
        onClick() {
            settings.store.expanded = !settings.store.expanded;
            refresh();
        },
    });
}

function schedule() {
    timer ??= setTimeout(() => {
        timer = undefined;
        refresh();
    }, 1000);
}

definePlugin({
    name: "QuietDMCollapse",
    description: "Folds DMs that have been quiet for a while out of the DM list. A header button shows or hides them.",
    tags: ["Organisation", "Friends"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        READY: schedule,
        MESSAGE_CREATE({ guild_id }: { guild_id?: string; }) {
            if (!guild_id) schedule();
        },
        MESSAGE_ACK: schedule,
        CHANNEL_CREATE: schedule,
        CHANNEL_DELETE: schedule,
        "equicord:channel-select": schedule,
    },

    start() {
        active = true;
        refresh();
        interval = setInterval(refresh, 3_600_000);
    },

    stop() {
        active = false;
        clearTimeout(timer);
        clearInterval(interval);
        timer = undefined;
        removeButton?.();
        removeButton = undefined;
        unregisterStyle(ID);
    },
});
