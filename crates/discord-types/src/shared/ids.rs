use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::str::FromStr;

pub const TIMESTAMP_SHIFT: u32 = 22;

pub enum UserMarker {}
pub enum ChannelMarker {}
pub enum GuildMarker {}
pub enum MessageMarker {}
pub enum RoleMarker {}

pub type UserId = Id<UserMarker>;
pub type ChannelId = Id<ChannelMarker>;
pub type GuildId = Id<GuildMarker>;
pub type MessageId = Id<MessageMarker>;
pub type RoleId = Id<RoleMarker>;

#[repr(transparent)]
pub struct Id<M> {
    value: u64,
    marker: PhantomData<fn(M) -> M>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseIdError {
    Empty,
    NotDecimal,
    LeadingZero,
    TooLarge,
}

impl<M> Id<M> {
    pub const fn new(value: u64) -> Id<M> {
        Id {
            value,
            marker: PhantomData,
        }
    }

    pub const fn get(self) -> u64 {
        self.value
    }

    pub const fn millis_since_discord_epoch(self) -> u64 {
        self.value >> TIMESTAMP_SHIFT
    }
}

impl<M> Clone for Id<M> {
    fn clone(&self) -> Id<M> {
        *self
    }
}

impl<M> Copy for Id<M> {}

impl<M> PartialEq for Id<M> {
    fn eq(&self, other: &Id<M>) -> bool {
        self.value == other.value
    }
}

impl<M> Eq for Id<M> {}

impl<M> PartialOrd for Id<M> {
    fn partial_cmp(&self, other: &Id<M>) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<M> Ord for Id<M> {
    fn cmp(&self, other: &Id<M>) -> Ordering {
        self.value.cmp(&other.value)
    }
}

impl<M> Hash for Id<M> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

impl<M> fmt::Debug for Id<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.value)
    }
}

impl<M> fmt::Display for Id<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, f)
    }
}

impl<M> FromStr for Id<M> {
    type Err = ParseIdError;

    fn from_str(text: &str) -> Result<Id<M>, ParseIdError> {
        if text.is_empty() {
            return Err(ParseIdError::Empty);
        }
        if !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ParseIdError::NotDecimal);
        }
        if text.len() > 1 && text.starts_with('0') {
            return Err(ParseIdError::LeadingZero);
        }
        text.parse().map(Id::new).map_err(|_| ParseIdError::TooLarge)
    }
}

impl fmt::Display for ParseIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ParseIdError::Empty => "the id is empty",
            ParseIdError::NotDecimal => "the id is not decimal digits",
            ParseIdError::LeadingZero => "the id starts with a zero",
            ParseIdError::TooLarge => "the id does not fit in 64 bits",
        })
    }
}

impl std::error::Error for ParseIdError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_reads_and_prints_the_decimal_text_discord_sends() {
        let owner: UserId = "848339671629299742".parse().unwrap();
        let other: UserId = "1".parse().unwrap();
        assert_eq!(owner.get(), 848339671629299742);
        assert_eq!(other.get(), 1);
        assert_ne!(owner, other);
        assert_eq!(owner.to_string(), "848339671629299742");
        assert_eq!(other.to_string(), "1");
        assert_eq!(UserId::new(u64::MAX).to_string(), "18446744073709551615");
        assert_eq!("0".parse::<UserId>(), Ok(UserId::new(0)));
    }

    #[test]
    fn each_malformed_id_is_refused_by_name() {
        assert_eq!("".parse::<UserId>(), Err(ParseIdError::Empty));
        assert_eq!("+1".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!("-1".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!(" 1".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!("1a".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!("01".parse::<UserId>(), Err(ParseIdError::LeadingZero));
        assert_eq!("00".parse::<UserId>(), Err(ParseIdError::LeadingZero));
        assert_eq!("18446744073709551616".parse::<UserId>(), Err(ParseIdError::TooLarge));
    }

    #[test]
    fn the_timestamp_comes_from_the_top_bits_after_the_discord_epoch() {
        let owner = UserId::new(848339671629299742);
        assert_eq!(owner.millis_since_discord_epoch(), 202259939105);
        assert_eq!(UserId::new(1).millis_since_discord_epoch(), 0);
    }
}
