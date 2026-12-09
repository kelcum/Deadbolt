import type { Snowflake } from "./ids";

export interface Guild {
    id: Snowflake;
    name: string;
}

export interface GuildProperties {
    name: string;
}

export interface GatewayGuild {
    id: Snowflake;
    name?: string;
    properties?: GuildProperties;
    unavailable?: boolean;
}

export interface GuildDelete {
    id: Snowflake;
    unavailable?: boolean;
}
