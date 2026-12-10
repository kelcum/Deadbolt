use std::fmt;

use super::ids::{ChannelId, MessageId, UserId};

pub const CURRENT_USER: &str = "/users/@me";
pub const CURRENT_USER_GUILDS: &str = "/users/@me/guilds";
pub const CURRENT_USER_CHANNELS: &str = "/users/@me/channels";
pub const CURRENT_USER_RELATIONSHIPS: &str = "/users/@me/relationships";
pub const PRELOADED_USER_SETTINGS: &str = "/users/@me/settings-proto/1";
pub const OAUTH2_AUTHORIZE: &str = "/oauth2/authorize";
pub const RESPONSE_TYPE_CODE: &str = "code";
pub const SCOPE_IDENTIFY: &str = "identify";
pub const SCIENCE_HOST: &str = "science.discord.com";

const CHANNELS: &str = "/channels/";
const MESSAGES: &str = "/messages";

wire_enum!(IntegrationType(u8), UnknownIntegrationType, "integration type" {
    GuildInstall = 0,
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageRoute {
    Create(ChannelId),
    Edit(ChannelId, MessageId),
}

pub fn user_profile(user: UserId) -> String {
    format!("/users/{user}/profile")
}

impl MessageRoute {
    pub fn parse(route: &str) -> Option<MessageRoute> {
        let ids = route.strip_prefix(CHANNELS)?;
        if let Some(channel) = ids.strip_suffix(MESSAGES).and_then(|channel| channel.parse().ok()) {
            return Some(MessageRoute::Create(channel));
        }
        let (channel, message) = ids.split_once(MESSAGES)?;
        let message = message.strip_prefix('/')?;
        Some(MessageRoute::Edit(channel.parse().ok()?, message.parse().ok()?))
    }
}

impl fmt::Display for MessageRoute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageRoute::Create(channel) => write!(f, "{CHANNELS}{channel}{MESSAGES}"),
            MessageRoute::Edit(channel, message) => write!(f, "{CHANNELS}{channel}{MESSAGES}/{message}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: u64 = 848339671629299742;

    #[test]
    fn a_profile_route_names_the_user() {
        assert_eq!(user_profile(UserId::new(OWNER)), "/users/848339671629299742/profile");
    }

    #[test]
    fn message_routes_read_and_print_the_paths_phoenix_sends() {
        let create = MessageRoute::Create(ChannelId::new(OWNER));
        let edit = MessageRoute::Edit(ChannelId::new(OWNER), MessageId::new(1));
        assert_eq!(create.to_string(), "/channels/848339671629299742/messages");
        assert_eq!(edit.to_string(), "/channels/848339671629299742/messages/1");
        assert_eq!(
            MessageRoute::parse("/channels/848339671629299742/messages"),
            Some(create)
        );
        assert_eq!(
            MessageRoute::parse("/channels/848339671629299742/messages/1"),
            Some(edit)
        );
        assert_eq!(
            MessageRoute::parse("/channels/1/messages/848339671629299742"),
            Some(MessageRoute::Edit(ChannelId::new(1), MessageId::new(OWNER)))
        );
    }

    #[test]
    fn other_routes_are_not_message_routes() {
        for route in [
            "/users/@me",
            "/channels//messages",
            "/channels/1/messages/",
            "/channels/1/messagesx",
            "/channels/1/messages2",
            "/channels/a/messages",
            "/channels/1/messages/a",
            "/channels/1/messages/2/messages",
            "/channels/1/messages/2/reactions",
            "/channels/+1/messages",
            "/channels/01/messages",
            "/channels/007/messages/08",
            "/channels/1/messages/01",
            "/channels/18446744073709551616/messages",
            "/channels/1/messages/18446744073709551616",
            "/guilds/1/messages",
        ] {
            assert_eq!(MessageRoute::parse(route), None, "{route}");
        }
    }

    #[test]
    fn integration_types_are_their_wire_values() {
        assert_eq!(IntegrationType::try_from(0), Ok(IntegrationType::GuildInstall));
        assert_eq!(u8::from(IntegrationType::GuildInstall), 0);
    }

    #[test]
    fn an_unsupported_integration_type_is_named_with_its_value() {
        assert_eq!(IntegrationType::try_from(255), Err(UnknownIntegrationType(255)));
        assert_eq!(
            UnknownIntegrationType(255).to_string(),
            "unsupported integration type 255"
        );
    }
}
