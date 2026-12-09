import type { Snowflake } from "./ids";

export interface User {
    id: Snowflake;
    username: string;
    global_name?: string | null;
}
