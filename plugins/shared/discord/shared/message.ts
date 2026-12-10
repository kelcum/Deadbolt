import type { Snowflake } from "./ids";
import type { User } from "./user";

export const enum MessageType {
    Default = 0,
    Reply = 19,
}

export const enum MessageFlags {
    SuppressNotifications = 1 << 12,
}

export const enum TimestampStyle {
    ShortTime = "t",
}

export interface MessageReference {
    message_id?: Snowflake;
    channel_id?: Snowflake;
}

export interface Message {
    id: Snowflake;
    channel_id: Snowflake;
    guild_id?: Snowflake;
    type: number;
    content: string;
    author: User;
    mentions: User[];
    mention_roles: Snowflake[];
    mention_everyone: boolean;
    message_reference?: MessageReference;
    referenced_message?: Pick<Message, "author"> | null;
}

export type MessageUpdate = Partial<Message>;

export interface Emoji {
    name: string | null;
}

export interface MessageReactionAdd {
    user_id: Snowflake;
    channel_id: Snowflake;
    message_author_id?: Snowflake;
    emoji: Emoji;
}

export interface VoiceChannelEffectSend {
    emoji?: Emoji | null;
}

export function timestampTag(seconds: number, style: TimestampStyle) {
    return `<t:${seconds}:${style}>`;
}
