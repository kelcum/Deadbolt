import type { Snowflake } from "./ids";
import type { User } from "./user";

export const enum RelationshipType {
    Friend = 1,
    Blocked = 2,
    IncomingRequest = 3,
    OutgoingRequest = 4,
}

export interface Relationship {
    id: Snowflake;
    type: number;
    user?: Pick<User, "username">;
}

export interface RemovedRelationship {
    id: Snowflake;
    type: number;
}
