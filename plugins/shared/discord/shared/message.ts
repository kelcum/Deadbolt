import type { Snowflake } from "./ids";
import type { User } from "./user";

export const enum MessageType {
    Default = 0,
}

export const enum MessageFlags {
    SuppressNotifications = 1 << 12,
}

export const enum TimestampStyle {
    ShortTime = "t",
}

export interface Message {
    type: number;
    author: User;
    mentions: User[];
    mention_roles: Snowflake[];
    mention_everyone: boolean;
}

export type MessageUpdate = Partial<Message>;

export function timestampTag(seconds: number, style: TimestampStyle) {
    return `<t:${seconds}:${style}>`;
}
