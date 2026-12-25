import * as DataStore from "@api/DataStore";
import { ChannelStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openChannel } from "@utils/native";
import definePlugin from "@utils/types";

interface PreviousChannel {
    guildId: string | null;
    channelId: string | null;
}

let didStart = false;
let pending: PreviousChannel | undefined;
let previous: PreviousChannel | undefined;
let account: string | undefined;

function restore() {
    if (!pending?.channelId || !ChannelStore.getChannel(pending.channelId)) return;
    if (openChannel?.(pending.channelId, pending.guildId)) pending = undefined;
}

function save(data: PreviousChannel) {
    previous = data;
    pending = undefined;
    void DataStore.set("KeepCurrentChannel_previousData", data);
}

definePlugin({
    name: "KeepCurrentChannel",
    description: "Attempt to navigate to the channel you were in before switching accounts or loading Discord.",
    tags: ["Utility", "Organisation"],
    authors: [Devs.Nuckyz],
    isVencord: true,

    gateway: {
        "equicord:channel-select"({ channelId, guildId }: { channelId: string; guildId: string | null; }) {
            if (didStart) save({ guildId, channelId });
        },
        READY({ user }) {
            if (account && user?.id && user.id !== account) pending = previous;
            account = user?.id;
            restore();
        },
        GUILD_CREATE({ id }) {
            if (pending?.guildId === id) restore();
        },
        CHANNEL_CREATE({ id }) {
            if (pending?.channelId === id) restore();
        },
        THREAD_CREATE({ id }) {
            if (pending?.channelId === id) restore();
        },
    },

    async start() {
        account = UserStore.getCurrentUser()?.id;
        previous = await DataStore.get<PreviousChannel>("KeepCurrentChannel_previousData");
        if (!previous) {
            const channelId = SelectedChannelStore.getChannelId() ?? null;
            save({ guildId: channelId ? ChannelStore.getChannel(channelId)?.guild_id ?? null : null, channelId });
        } else {
            pending = previous;
            restore();
        }
        didStart = true;
    },

    stop() {
        didStart = false;
        pending = undefined;
        previous = undefined;
        account = undefined;
    },
});
