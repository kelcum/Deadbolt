import { addContextMenuItem } from "@api/ContextMenu";
import { ChannelStore, UserStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { findAuthorMessage } from "@utils/messageSearch";
import { openChannel, showToast } from "@utils/native";
import definePlugin from "@utils/types";

const cleanups: (() => void)[] = [];

async function findLastActive(userId: string, channelId: string | undefined, guildId: string | null | undefined) {
    if (!userId || !channelId) {
        showToast?.("Channel information not available.", "critical");
        return;
    }

    const channel = ChannelStore.getChannel(channelId);
    const guild = channel?.guild_id ?? guildId;
    const resolvedGuildId = channel?.type === 1 || channel?.type === 3 || !guild || guild === "@me" ? null : guild;

    try {
        const messageId = await findAuthorMessage(resolvedGuildId, channelId, userId, "desc");
        if (!messageId) {
            showToast?.("Couldn't find any recent messages from this user.", "critical");
            return;
        }

        if (!openChannel?.(channelId, resolvedGuildId, messageId)) showToast?.("Failed to jump to message.", "critical");
    } catch (error) {
        log.error("Error finding last message:", error);
        showToast?.("Failed to find messages. Check console for details.", "critical");
    }
}

definePlugin({
    name: "LastActive",
    description: "A plugin to jump to last active message from yourself or another user in a channel/server.",
    tags: ["Chat", "Utility"],
    authors: [EquicordDevs.Crxa],

    start() {
        const onChannelClick = (event: Equicord.UiClickEvent) => {
            const userId = UserStore.getCurrentUser()?.id || "";
            void findLastActive(userId, event.channelId, event.guildId);
        };

        cleanups.push(
            addContextMenuItem("channel-context", {
                icon: "icons/Clock.svg",
                id: "vc-last-active-channel",
                color: "#aa6746",
                label: "Your Last Message",
                onClick: onChannelClick,
            }),
            addContextMenuItem("thread-context", {
                icon: "icons/Clock.svg",
                id: "vc-last-active-thread",
                color: "#aa6746",
                label: "Your Last Message",
                onClick: onChannelClick,
            }),
            addContextMenuItem("user-context", {
                icon: "icons/UserClock.svg",
                id: "vc-last-active-user",
                color: "#aa6746",
                label: "User's Last Message",
                render: ({ userId, channelId }) => userId && channelId ? {} : null,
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
});
