import type { WireChannel } from "./channel";
import type { Guild } from "./guild";
import type { Relationship } from "./relationship";
import type { User } from "./user";

export const enum Route {
    CurrentUser = "/users/@me",
    CurrentUserGuilds = "/users/@me/guilds",
    CurrentUserChannels = "/users/@me/channels",
    CurrentUserRelationships = "/users/@me/relationships",
    PreloadedUserSettings = "/users/@me/settings-proto/1",
}

declare global {
    namespace Equicord {
        interface GetRoutes {
            [Route.CurrentUser]: User;
            [Route.CurrentUserGuilds]: Guild[];
            [Route.CurrentUserChannels]: WireChannel[];
            [Route.CurrentUserRelationships]: Relationship[];
            [Route.PreloadedUserSettings]: { settings: string; };
        }
    }
}
