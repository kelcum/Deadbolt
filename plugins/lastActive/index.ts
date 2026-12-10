const { definePlugin, ui, stores, messages, RestAPI, native, log } = equicord;

const cleanups: (() => void)[] = [];

function buildLink(guildId: string | null | undefined, channelId: string, messageId: string): string {
    return `https://discord.com/channels/${guildId && guildId !== "@me" ? guildId : "@me"}/${channelId}/${messageId}`;
}

async function findLastActive(
    userId: string,
    channelId: string | undefined,
    guildId: string | null | undefined,
    replyToChannel?: string,
) {
    if (!userId) {
        if (replyToChannel) messages.sendBotMessage(replyToChannel, "Usage: /lastactive [userId]");
        else native.showToast?.("Channel information not available.", "critical");
        return;
    }

    const rawGuildId = guildId ?? (channelId ? (stores.channel(channelId)?.guild_id ?? null) : null);
    const isDM = !rawGuildId || rawGuildId === "@me";
    const resolvedGuildId = isDM ? "@me" : rawGuildId;

    const searchUrl = isDM
        ? (channelId ? `/channels/${channelId}/messages/search` : null)
        : `/guilds/${resolvedGuildId}/messages/search`;

    if (!searchUrl) {
        if (replyToChannel) messages.sendBotMessage(replyToChannel, "Channel information not available.");
        else native.showToast?.("Channel information not available.", "critical");
        return;
    }

    try {
        const res = await RestAPI.get({
            url: searchUrl,
            query: {
                author_id: userId,
                channel_id: channelId,
                sort_by: "timestamp",
                sort_order: "desc",
                offset: 0,
            },
        });

        const msg = res.body?.messages?.flat().find((item: any) => item?.author?.id === userId);
        if (!msg?.id) {
            if (replyToChannel) messages.sendBotMessage(replyToChannel, `Couldn't find any recent messages from user ${userId}.`);
            else native.showToast?.("Couldn't find any recent messages from this user.", "critical");
            return;
        }

        const targetChannelId = String(msg.channel_id || channelId || "");
        const url = buildLink(resolvedGuildId, targetChannelId, String(msg.id));
        if (replyToChannel) {
            messages.sendBotMessage(replyToChannel, `Last active message by ${userId}: ${url}`);
        } else {
            native.openExternal?.(url.replace("https://discord.com", "discord://-"));
        }
    } catch (error) {
        log.error("Error finding last message:", error);
        if (replyToChannel) messages.sendBotMessage(replyToChannel, `Failed to find messages for ${userId}.`);
        else native.showToast?.("Failed to find messages. Check console for details.", "critical");
    }
}

definePlugin({
    name: "LastActive",
    description: "A plugin to jump to last active message from yourself or another user in a channel/server.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Crxa", id: "711604934201704469" }],

    start() {
        const onChannelClick = (event: Equicord.UiClickEvent) => {
            const userId = stores.me()?.id || "";
            void findLastActive(userId, event.channelId, event.guildId);
        };

        cleanups.push(
            ui.contextMenus.add("channel-context", {
                icon: "icons/Clock.svg",
                id: "vc-last-active-channel",
                label: "Your Last Message",
                onClick: onChannelClick,
            }),
            ui.contextMenus.add("thread-context", {
                icon: "icons/Clock.svg",
                id: "vc-last-active-thread",
                label: "Your Last Message",
                onClick: onChannelClick,
            }),
            ui.contextMenus.add("user-context", {
                icon: "icons/UserClock.svg",
                id: "vc-last-active-user",
                label: "User's Last Message",
                onClick(event) {
                    const userId = event.userId || "";
                    if (!userId) return;
                    void findLastActive(userId, event.channelId, event.guildId);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "lastactive",
            description: "Find the most recent message from a user in this channel or server",
            usage: "/lastactive [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                void findLastActive(userId, ctx.channelId, undefined, ctx.channelId);
                return { cancel: true };
            },
        },
    ],
});
