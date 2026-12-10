import type { Snowflake } from "./ids";
import type { User } from "./user";
import type { VoiceStateUpdate } from "./voice";

export const enum ChannelType {
    Dm = 1,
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
    voice_states?: Pick<VoiceStateUpdate, "user_id">[];
}
