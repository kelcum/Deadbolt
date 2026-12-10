import type { PrivateCall, RecipientChange, WireChannel } from "./channel";
import type { GatewayGuild, GuildDelete } from "./guild";
import type { Snowflake } from "./ids";
import type { Message, MessageReactionAdd, MessageUpdate, VoiceChannelEffectSend } from "./message";
import type { Relationship, RemovedRelationship } from "./relationship";
import type { User } from "./user";
import type { VoiceStateUpdate } from "./voice";

export interface Ready {
    user: Pick<User, "id">;
}

export interface UserSettingsProtoUpdate {
    settings: { type: number; proto: string; };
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
            MESSAGE_REACTION_ADD: MessageReactionAdd;
            VOICE_CHANNEL_EFFECT_SEND: VoiceChannelEffectSend;
            TYPING_START: TypingStart;
            GUILD_CREATE: GatewayGuild;
            GUILD_DELETE: GuildDelete;
            CHANNEL_CREATE: WireChannel;
            CHANNEL_DELETE: WireChannel;
            CHANNEL_RECIPIENT_REMOVE: RecipientChange;
            RELATIONSHIP_ADD: Relationship;
            RELATIONSHIP_UPDATE: Relationship;
            RELATIONSHIP_REMOVE: RemovedRelationship;
            USER_SETTINGS_PROTO_UPDATE: UserSettingsProtoUpdate;
            VOICE_STATE_UPDATE: VoiceStateUpdate;
        }
    }
}
