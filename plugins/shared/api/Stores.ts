const { stores } = equicord;

export const UserStore = Object.freeze({ getCurrentUser: stores.me, getUser: stores.user });
export const GuildStore = Object.freeze({ getGuild: stores.guild, getGuilds: stores.guilds });
export const ChannelStore = Object.freeze({ getChannel: stores.channel, getChannels: stores.channels });
export const SelectedChannelStore = Object.freeze({ getChannelId: stores.activeChannelId });
export const WindowStore = Object.freeze({ isFocused: stores.windowFocused });
export const RelationshipStore = Object.freeze({ getRelationship: stores.relationship, getFriends: stores.friends, getBlocked: stores.blocked });
export const VoiceStateStore = Object.freeze({ getVoiceStateForUser: stores.voiceState, getVoiceStatesForChannel: stores.voiceChannelUsers });
export const PresenceStore = Object.freeze({ getPresence: stores.presence, getStatus: stores.status });
export const MessageStore = Object.freeze({ getMessage: stores.message, getMessages: stores.messages });
