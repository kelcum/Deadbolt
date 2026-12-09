import type { PrivateCall, RecipientChange, WireChannel } from "./channel";
import type { GatewayGuild, GuildDelete } from "./guild";
import type { Snowflake } from "./ids";
import type { Message, MessageUpdate } from "./message";
import type { Relationship, RemovedRelationship } from "./relationship";
import type { User } from "./user";

export interface Ready {
    user: Pick<User, "id">;
}

export interface TypingStart {
    guild_id?: Snowflake;
}

declare global {
    namespace Equicord {
        interface GatewayEvents {
            READY: Ready;
            CALL_CREATE: PrivateCall;
            CALL_UPDATE: PrivateCall;
            MESSAGE_CREATE: Message;
            MESSAGE_UPDATE: MessageUpdate;
            TYPING_START: TypingStart;
            GUILD_CREATE: GatewayGuild;
            GUILD_DELETE: GuildDelete;
            CHANNEL_CREATE: WireChannel;
            CHANNEL_DELETE: WireChannel;
            CHANNEL_RECIPIENT_REMOVE: RecipientChange;
            RELATIONSHIP_ADD: Relationship;
            RELATIONSHIP_UPDATE: Relationship;
            RELATIONSHIP_REMOVE: RemovedRelationship;
        }
    }
}
