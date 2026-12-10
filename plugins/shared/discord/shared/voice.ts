import type { Snowflake } from "./ids";

export interface VoiceStateUpdate {
    user_id: Snowflake;
    guild_id?: Snowflake;
    channel_id: Snowflake | null;
    session_id?: string;
}
