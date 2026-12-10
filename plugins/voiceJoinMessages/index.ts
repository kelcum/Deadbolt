import type { VoiceStateUpdate } from "../shared/discord";

const { OptionType, commands, definePlugin, definePluginSettings, stores } = equicord;

const settings = definePluginSettings({
    friendDirectMessages: {
        type: OptionType.BOOLEAN,
        description: "Recieve notifications in your friends' DMs when they join a voice channel",
        default: true,
    },
    friendDirectMessagesShowMembers: {
        type: OptionType.BOOLEAN,
        description: "Show a list of other members in the voice channel when recieving a DM notification of your friend joining a voice channel",
        default: true,
    },
    friendDirectMessagesShowMemberCount: {
        type: OptionType.BOOLEAN,
        description: "Show the count of other members in the voice channel when recieving a DM notification of your friend joining a voice channel",
        default: false,
    },
    friendDirectMessagesSelf: {
        type: OptionType.BOOLEAN,
        description: "Recieve notifications in your friends' DMs even if you are in the same voice channel as them",
        default: false,
    },
    friendDirectMessagesSilent: {
        type: OptionType.BOOLEAN,
        description: "Join messages in your friends DMs will be silent",
        default: false,
    },
    allowedFriends: {
        type: OptionType.STRING,
        description: "Comma or space separated list of friends' user IDs you want to recieve join messages from",
        default: "",
    },
    ignoredFriends: {
        type: OptionType.STRING,
        description: "Comma or space separated list of friends' user IDs you do NOT want to recieve join messages from",
        default: "",
    },
    ignoreBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Do not send messages about blocked users joining/leaving/moving voice channels",
        default: true,
    },
});

function list(text: string) {
    return text.split(",").join(" ").split(" ").filter(i => i.length > 0);
}

definePlugin({
    name: "VoiceJoinMessages",
    description: "Recieve client-side ephemeral messages when your friends join voice channels",
    authors: [
        { name: "Sqaaakoi", id: "259558259491340288" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Servers", "Utility", "Voice"],
    settings,
    // Before Phoenix takes the event, so the state copy still has the channel the user was in.
    gatewayBefore: {
        VOICE_STATE_UPDATE({ user_id: userId, channel_id: channelId }: VoiceStateUpdate) {
            const clientUserId = stores.currentUser()?.id;
            const oldChannelId = stores.voiceState(userId)?.channel_id;
            if (settings.store.ignoreBlockedUsers && stores.isBlocked(userId)) return;
            if (oldChannelId === channelId) return;

            const allowList = list(settings.store.allowedFriends);
            if (!settings.store.friendDirectMessages || oldChannelId || !channelId || userId === clientUserId
                || !stores.isFriend(userId) || list(settings.store.ignoredFriends).includes(userId)
                || allowList.length > 0 && !allowList.includes(userId)) return;

            const channel = stores.channel(channelId);
            if (!channel || channel.guild_id && !stores.can("VIEW_CHANNEL", channelId)) return;

            const selfInChannel = !!clientUserId && stores.voiceState(clientUserId)?.channel_id === channelId;
            let memberListContent = "";
            if (settings.store.friendDirectMessagesShowMembers || settings.store.friendDirectMessagesShowMemberCount) {
                const otherMembers = stores.voiceStates(channelId).filter(vs => vs.user_id !== userId && stores.user(vs.user_id));
                const otherMembersCount = otherMembers.length;
                if (otherMembersCount <= 0) {
                    memberListContent += ", nobody else is in the voice channel";
                } else if (settings.store.friendDirectMessagesShowMemberCount) {
                    memberListContent += ` with ${otherMembersCount} other member${otherMembersCount === 1 ? "s" : ""}`;
                }
                if (settings.store.friendDirectMessagesShowMembers && otherMembersCount > 0) {
                    const mentions = otherMembers.map(vs => `<@${vs.user_id}>`);
                    memberListContent += settings.store.friendDirectMessagesShowMemberCount ? ", " : " with ";
                    memberListContent += mentions.length === 1 ? mentions[0] : `${mentions.slice(0, -1).join(", ")} and ${mentions.at(-1)}`;
                }
            }

            const dmChannelId = stores.dmChannelId(userId);
            const author = stores.user(userId);
            if (dmChannelId && author && (selfInChannel ? settings.store.friendDirectMessagesSelf : true)) {
                commands.sendBotMessage(dmChannelId, {
                    content: `Joined voice channel <#${channelId}>${memberListContent}`,
                    flags: settings.store.friendDirectMessagesSilent ? 64 + 4096 : 64,
                    author: { ...author, bot: false },
                });
            }
        },
    },
});
