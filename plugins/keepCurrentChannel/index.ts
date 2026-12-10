import type { Ready } from "../shared/discord";

const { actions, definePlugin, storage, stores } = equicord;

type PreviousChannel = {
    guildId: string | null;
    channelId: string | null;
};

let didStart = false;
let userId: string | undefined;
let previousCache: PreviousChannel | undefined;

function save(data: PreviousChannel) {
    previousCache = data;
    storage.set("KeepCurrentChannel_previousData", data);
}

async function restore({ channelId, guildId }: PreviousChannel) {
    if (!channelId) return;
    for (let i = 0; i < 20 && !stores.channel(channelId); i++) {
        await new Promise(resolve => setTimeout(resolve, 250));
    }
    // A guild Phoenix loads after READY reaches equicord.stores without its channels.
    if (!stores.channel(channelId) && (!guildId || stores.channels(guildId).length)) return;

    actions.openChannel(channelId, guildId ?? undefined);
}

function load() {
    previousCache = storage.get<PreviousChannel | undefined>("KeepCurrentChannel_previousData");
    if (!previousCache) {
        save({
            guildId: actions.getGuildId() ?? null,
            channelId: actions.getChannelId() ?? null,
        });
    } else {
        restore(previousCache);
    }

    didStart = true;
}

definePlugin({
    name: "KeepCurrentChannel",
    description: "Attempt to navigate to the channel you were in before switching accounts or loading Discord.",
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],
    tags: ["Utility", "Organisation"],
    start() {
        actions.onChannelSelect(channelId => {
            if (didStart) save({ guildId: stores.channel(channelId)?.guild_id ?? actions.getGuildId() ?? null, channelId });
        });
        userId = stores.currentUser()?.id;
        if (userId) load();
    },
    stop() {
        didStart = false;
    },
    gateway: {
        // Phoenix has no logout event, a READY for another user is the account switch.
        READY({ user }: Ready) {
            if (!didStart) load();
            else if (user.id !== userId && previousCache) restore(previousCache);
            userId = user.id;
        },
    },
});
