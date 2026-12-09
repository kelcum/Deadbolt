use std::fmt;
use std::ops::{BitAnd, BitOr, Not};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Permissions(u64);

wire_enum!(OverwriteType(u8), UnknownOverwriteType, "overwrite type" {
    Role = 0,
    Member = 1,
});

impl Permissions {
    pub const CREATE_INSTANT_INVITE: Permissions = Permissions(1 << 0);
    pub const KICK_MEMBERS: Permissions = Permissions(1 << 1);
    pub const BAN_MEMBERS: Permissions = Permissions(1 << 2);
    pub const ADMINISTRATOR: Permissions = Permissions(1 << 3);
    pub const MANAGE_CHANNELS: Permissions = Permissions(1 << 4);
    pub const MANAGE_GUILD: Permissions = Permissions(1 << 5);
    pub const ADD_REACTIONS: Permissions = Permissions(1 << 6);
    pub const VIEW_AUDIT_LOG: Permissions = Permissions(1 << 7);
    pub const PRIORITY_SPEAKER: Permissions = Permissions(1 << 8);
    pub const STREAM: Permissions = Permissions(1 << 9);
    pub const VIEW_CHANNEL: Permissions = Permissions(1 << 10);
    pub const SEND_MESSAGES: Permissions = Permissions(1 << 11);
    pub const SEND_TTS_MESSAGES: Permissions = Permissions(1 << 12);
    pub const MANAGE_MESSAGES: Permissions = Permissions(1 << 13);
    pub const EMBED_LINKS: Permissions = Permissions(1 << 14);
    pub const ATTACH_FILES: Permissions = Permissions(1 << 15);
    pub const READ_MESSAGE_HISTORY: Permissions = Permissions(1 << 16);
    pub const MENTION_EVERYONE: Permissions = Permissions(1 << 17);
    pub const USE_EXTERNAL_EMOJIS: Permissions = Permissions(1 << 18);
    pub const VIEW_GUILD_INSIGHTS: Permissions = Permissions(1 << 19);
    pub const CONNECT: Permissions = Permissions(1 << 20);
    pub const SPEAK: Permissions = Permissions(1 << 21);
    pub const MUTE_MEMBERS: Permissions = Permissions(1 << 22);
    pub const DEAFEN_MEMBERS: Permissions = Permissions(1 << 23);
    pub const MOVE_MEMBERS: Permissions = Permissions(1 << 24);
    pub const USE_VAD: Permissions = Permissions(1 << 25);
    pub const CHANGE_NICKNAME: Permissions = Permissions(1 << 26);
    pub const MANAGE_NICKNAMES: Permissions = Permissions(1 << 27);
    pub const MANAGE_ROLES: Permissions = Permissions(1 << 28);
    pub const MANAGE_WEBHOOKS: Permissions = Permissions(1 << 29);
    pub const MANAGE_GUILD_EXPRESSIONS: Permissions = Permissions(1 << 30);
    pub const USE_APPLICATION_COMMANDS: Permissions = Permissions(1 << 31);
    pub const REQUEST_TO_SPEAK: Permissions = Permissions(1 << 32);
    pub const MANAGE_EVENTS: Permissions = Permissions(1 << 33);
    pub const MANAGE_THREADS: Permissions = Permissions(1 << 34);
    pub const CREATE_PUBLIC_THREADS: Permissions = Permissions(1 << 35);
    pub const CREATE_PRIVATE_THREADS: Permissions = Permissions(1 << 36);
    pub const USE_EXTERNAL_STICKERS: Permissions = Permissions(1 << 37);
    pub const SEND_MESSAGES_IN_THREADS: Permissions = Permissions(1 << 38);
    pub const USE_EMBEDDED_ACTIVITIES: Permissions = Permissions(1 << 39);
    pub const MODERATE_MEMBERS: Permissions = Permissions(1 << 40);
    pub const VIEW_CREATOR_MONETIZATION_ANALYTICS: Permissions = Permissions(1 << 41);
    pub const USE_SOUNDBOARD: Permissions = Permissions(1 << 42);
    pub const CREATE_GUILD_EXPRESSIONS: Permissions = Permissions(1 << 43);
    pub const CREATE_EVENTS: Permissions = Permissions(1 << 44);
    pub const USE_EXTERNAL_SOUNDS: Permissions = Permissions(1 << 45);
    pub const SEND_VOICE_MESSAGES: Permissions = Permissions(1 << 46);
    pub const SET_VOICE_CHANNEL_STATUS: Permissions = Permissions(1 << 48);
    pub const SEND_POLLS: Permissions = Permissions(1 << 49);
    pub const USE_EXTERNAL_APPS: Permissions = Permissions(1 << 50);
    pub const PIN_MESSAGES: Permissions = Permissions(1 << 51);
    pub const BYPASS_SLOWMODE: Permissions = Permissions(1 << 52);

    pub const NAMED: [(&'static str, Permissions); 52] = [
        ("CREATE_INSTANT_INVITE", Permissions::CREATE_INSTANT_INVITE),
        ("KICK_MEMBERS", Permissions::KICK_MEMBERS),
        ("BAN_MEMBERS", Permissions::BAN_MEMBERS),
        ("ADMINISTRATOR", Permissions::ADMINISTRATOR),
        ("MANAGE_CHANNELS", Permissions::MANAGE_CHANNELS),
        ("MANAGE_GUILD", Permissions::MANAGE_GUILD),
        ("ADD_REACTIONS", Permissions::ADD_REACTIONS),
        ("VIEW_AUDIT_LOG", Permissions::VIEW_AUDIT_LOG),
        ("PRIORITY_SPEAKER", Permissions::PRIORITY_SPEAKER),
        ("STREAM", Permissions::STREAM),
        ("VIEW_CHANNEL", Permissions::VIEW_CHANNEL),
        ("SEND_MESSAGES", Permissions::SEND_MESSAGES),
        ("SEND_TTS_MESSAGES", Permissions::SEND_TTS_MESSAGES),
        ("MANAGE_MESSAGES", Permissions::MANAGE_MESSAGES),
        ("EMBED_LINKS", Permissions::EMBED_LINKS),
        ("ATTACH_FILES", Permissions::ATTACH_FILES),
        ("READ_MESSAGE_HISTORY", Permissions::READ_MESSAGE_HISTORY),
        ("MENTION_EVERYONE", Permissions::MENTION_EVERYONE),
        ("USE_EXTERNAL_EMOJIS", Permissions::USE_EXTERNAL_EMOJIS),
        ("VIEW_GUILD_INSIGHTS", Permissions::VIEW_GUILD_INSIGHTS),
        ("CONNECT", Permissions::CONNECT),
        ("SPEAK", Permissions::SPEAK),
        ("MUTE_MEMBERS", Permissions::MUTE_MEMBERS),
        ("DEAFEN_MEMBERS", Permissions::DEAFEN_MEMBERS),
        ("MOVE_MEMBERS", Permissions::MOVE_MEMBERS),
        ("USE_VAD", Permissions::USE_VAD),
        ("CHANGE_NICKNAME", Permissions::CHANGE_NICKNAME),
        ("MANAGE_NICKNAMES", Permissions::MANAGE_NICKNAMES),
        ("MANAGE_ROLES", Permissions::MANAGE_ROLES),
        ("MANAGE_WEBHOOKS", Permissions::MANAGE_WEBHOOKS),
        ("MANAGE_GUILD_EXPRESSIONS", Permissions::MANAGE_GUILD_EXPRESSIONS),
        ("USE_APPLICATION_COMMANDS", Permissions::USE_APPLICATION_COMMANDS),
        ("REQUEST_TO_SPEAK", Permissions::REQUEST_TO_SPEAK),
        ("MANAGE_EVENTS", Permissions::MANAGE_EVENTS),
        ("MANAGE_THREADS", Permissions::MANAGE_THREADS),
        ("CREATE_PUBLIC_THREADS", Permissions::CREATE_PUBLIC_THREADS),
        ("CREATE_PRIVATE_THREADS", Permissions::CREATE_PRIVATE_THREADS),
        ("USE_EXTERNAL_STICKERS", Permissions::USE_EXTERNAL_STICKERS),
        ("SEND_MESSAGES_IN_THREADS", Permissions::SEND_MESSAGES_IN_THREADS),
        ("USE_EMBEDDED_ACTIVITIES", Permissions::USE_EMBEDDED_ACTIVITIES),
        ("MODERATE_MEMBERS", Permissions::MODERATE_MEMBERS),
        (
            "VIEW_CREATOR_MONETIZATION_ANALYTICS",
            Permissions::VIEW_CREATOR_MONETIZATION_ANALYTICS,
        ),
        ("USE_SOUNDBOARD", Permissions::USE_SOUNDBOARD),
        ("CREATE_GUILD_EXPRESSIONS", Permissions::CREATE_GUILD_EXPRESSIONS),
        ("CREATE_EVENTS", Permissions::CREATE_EVENTS),
        ("USE_EXTERNAL_SOUNDS", Permissions::USE_EXTERNAL_SOUNDS),
        ("SEND_VOICE_MESSAGES", Permissions::SEND_VOICE_MESSAGES),
        ("SET_VOICE_CHANNEL_STATUS", Permissions::SET_VOICE_CHANNEL_STATUS),
        ("SEND_POLLS", Permissions::SEND_POLLS),
        ("USE_EXTERNAL_APPS", Permissions::USE_EXTERNAL_APPS),
        ("PIN_MESSAGES", Permissions::PIN_MESSAGES),
        ("BYPASS_SLOWMODE", Permissions::BYPASS_SLOWMODE),
    ];

    pub const fn empty() -> Permissions {
        Permissions(0)
    }

    pub const fn from_bits_retain(bits: u64) -> Permissions {
        Permissions(bits)
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    pub fn all() -> Permissions {
        Permissions::NAMED
            .iter()
            .fold(Permissions::empty(), |all, &(_, permission)| all | permission)
    }

    pub fn named(name: &str) -> Option<Permissions> {
        Permissions::NAMED
            .iter()
            .find(|(other, _)| *other == name)
            .map(|&(_, permission)| permission)
    }

    pub const fn contains(self, other: Permissions) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Permissions {
    type Output = Permissions;

    fn bitor(self, other: Permissions) -> Permissions {
        Permissions(self.0 | other.0)
    }
}

impl BitAnd for Permissions {
    type Output = Permissions;

    fn bitand(self, other: Permissions) -> Permissions {
        Permissions(self.0 & other.0)
    }
}

impl Not for Permissions {
    type Output = Permissions;

    fn not(self) -> Permissions {
        Permissions(!self.0)
    }
}

impl fmt::Display for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_go_on_the_wire_as_decimal_text() {
        assert_eq!(Permissions::empty().to_string(), "0");
        assert_eq!(Permissions::BYPASS_SLOWMODE.to_string(), "4503599627370496");
    }

    #[test]
    fn named_permissions_are_their_wire_bits() {
        assert_eq!(
            Permissions::named("SEND_MESSAGES"),
            Some(Permissions::from_bits_retain(2048))
        );
        assert_eq!(
            Permissions::named("ADMINISTRATOR"),
            Some(Permissions::from_bits_retain(8))
        );
        assert_eq!(
            Permissions::named("REQUEST_TO_SPEAK"),
            Some(Permissions::from_bits_retain(4294967296))
        );
        assert_eq!(Permissions::named("send_messages"), None);
        assert_eq!(Permissions::named("NOBODY"), None);
    }

    #[test]
    fn every_named_permission_has_its_own_bit() {
        let mut seen = 0u64;
        for (name, permission) in Permissions::NAMED {
            assert_eq!(permission.bits().count_ones(), 1, "{name}");
            assert_eq!(seen & permission.bits(), 0, "{name}");
            seen |= permission.bits();
        }
        assert_eq!(Permissions::all().bits(), seen);
    }

    #[test]
    fn overwrite_types_are_their_wire_values() {
        assert_eq!(OverwriteType::try_from(0), Ok(OverwriteType::Role));
        assert_eq!(OverwriteType::try_from(1), Ok(OverwriteType::Member));
        assert_eq!(OverwriteType::try_from(2), Err(UnknownOverwriteType(2)));
    }
}
