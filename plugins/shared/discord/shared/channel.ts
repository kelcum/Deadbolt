import type { Snowflake } from "./ids";
import type { User } from "./user";

export const enum ChannelType {
    GroupDm = 3,
}

export interface WireChannel {
    id: Snowflake;
    type: number;
    name?: string | null;
    recipients?: Pick<User, "username">[];
}

export interface RecipientChange {
    channel_id: Snowflake;
    user: Pick<User, "id">;
}

export interface PrivateCall {
    channel_id: Snowflake;
    ringing?: Snowflake[];
}
