use std::fmt;
use std::ops::BitOr;

wire_enum!(MessageType(u8), UnknownMessageType, "message type" {
    Default = 0,
    Reply = 19,
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct MessageFlags(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Nonce(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimestampStyle {
    ShortTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownTimestampStyle(pub String);

impl MessageFlags {
    pub const SUPPRESS_NOTIFICATIONS: MessageFlags = MessageFlags(1 << 12);

    pub const fn empty() -> MessageFlags {
        MessageFlags(0)
    }

    pub const fn from_bits_retain(bits: u64) -> MessageFlags {
        MessageFlags(bits)
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for MessageFlags {
    type Output = MessageFlags;

    fn bitor(self, other: MessageFlags) -> MessageFlags {
        MessageFlags(self.0 | other.0)
    }
}

impl Nonce {
    pub const fn new(value: u64) -> Nonce {
        Nonce(value)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Nonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl TimestampStyle {
    pub const fn as_str(self) -> &'static str {
        match self {
            TimestampStyle::ShortTime => "t",
        }
    }
}

impl TryFrom<&str> for TimestampStyle {
    type Error = UnknownTimestampStyle;

    fn try_from(style: &str) -> Result<TimestampStyle, UnknownTimestampStyle> {
        match style {
            "t" => Ok(TimestampStyle::ShortTime),
            other => Err(UnknownTimestampStyle(other.to_owned())),
        }
    }
}

impl fmt::Display for UnknownTimestampStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsupported timestamp style {}", self.0)
    }
}

impl std::error::Error for UnknownTimestampStyle {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_types_are_their_wire_values() {
        for (wire, kind) in [(0, MessageType::Default), (19, MessageType::Reply)] {
            assert_eq!(MessageType::try_from(wire), Ok(kind));
            assert_eq!(u8::from(kind), wire);
        }
    }

    #[test]
    fn an_unsupported_message_type_is_named_with_its_value() {
        assert_eq!(MessageType::try_from(255), Err(UnknownMessageType(255)));
        assert_eq!(UnknownMessageType(255).to_string(), "unsupported message type 255");
    }

    #[test]
    fn message_flags_are_their_wire_bits_and_keep_unknown_ones() {
        assert_eq!(MessageFlags::SUPPRESS_NOTIFICATIONS.bits(), 4096);
        assert_eq!(MessageFlags::empty().bits(), 0);
        assert!(MessageFlags::empty().is_empty());
        let mixed = MessageFlags::from_bits_retain(1 << 40 | 4) | MessageFlags::SUPPRESS_NOTIFICATIONS;
        assert_eq!(mixed.bits(), 1 << 40 | 4096 | 4);
        assert!(!mixed.is_empty());
    }

    #[test]
    fn a_nonce_prints_as_the_decimal_text_phoenix_sends() {
        assert_eq!(Nonce::new(390884143749136386).to_string(), "390884143749136386");
        assert_eq!(Nonce::new(1).get(), 1);
        assert_ne!(Nonce::new(390884143749136386), Nonce::new(1));
    }

    #[test]
    fn timestamp_styles_are_their_markdown_letters() {
        assert_eq!(TimestampStyle::ShortTime.as_str(), "t");
        assert_eq!(TimestampStyle::try_from("t"), Ok(TimestampStyle::ShortTime));
    }

    #[test]
    fn an_unsupported_timestamp_style_is_named_with_its_text() {
        assert_eq!(
            TimestampStyle::try_from("x"),
            Err(UnknownTimestampStyle("x".to_owned()))
        );
        assert_eq!(
            UnknownTimestampStyle("x".to_owned()).to_string(),
            "unsupported timestamp style x"
        );
    }
}
