import { ChannelStore, MessageStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { setMentionOrder } from "@utils/native";
import definePlugin from "@utils/types";

let active = false;
let timer: ReturnType<typeof setTimeout> | undefined;

const newestFirst = (a?: string, b?: string) => Number(BigInt(b ?? 0) - BigInt(a ?? 0));

function refresh() {
    timer = undefined;
    if (!active) return;
    const channelId = SelectedChannelStore.getChannelId();
    const authors = channelId
        ? MessageStore.getMessages(channelId).sort((a, b) => newestFirst(a.id, b.id)).map(m => m.author?.id)
        : [];
    const dms = ChannelStore.getChannels()
        .filter(channel => channel.type === 1)
        .sort((a, b) => newestFirst(a.last_message_id, b.last_message_id))
        .map(channel => channel.recipient_ids?.[0] ?? channel.recipients?.[0]?.id);
    const order = new Set<string>([...authors, ...dms].filter(Boolean));
    order.delete(UserStore.getCurrentUser()?.id ?? "");
    setMentionOrder?.([...order]);
}

function schedule() {
    timer ??= setTimeout(refresh, 250);
}

definePlugin({
    name: "MentionRecentFirst",
    description: "Puts people who spoke recently in this chat, then people you DM, at the top of @ mention suggestions.",
    tags: ["Chat"],
    authors: [DeadboltDevs.K3],

    gateway: {
        READY: schedule,
        MESSAGE_CREATE({ channel_id, guild_id }: { channel_id: string; guild_id?: string; }) {
            if (!guild_id || channel_id === SelectedChannelStore.getChannelId()) schedule();
        },
        "equicord:channel-select": schedule,
        "equicord:messages-loaded": schedule,
    },

    start() {
        active = true;
        refresh();
    },

    stop() {
        active = false;
        clearTimeout(timer);
        timer = undefined;
        setMentionOrder?.([]);
    },
});
