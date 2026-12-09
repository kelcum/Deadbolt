wire_enum!(ChannelType(u8), UnknownChannelType, "channel type" {
    Dm = 1,
    GroupDm = 3,
    GuildCategory = 4,
    AnnouncementThread = 10,
    PublicThread = 11,
    PrivateThread = 12,
});

impl ChannelType {
    pub const fn is_thread(self) -> bool {
        matches!(
            self,
            ChannelType::AnnouncementThread | ChannelType::PublicThread | ChannelType::PrivateThread
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_types_are_their_wire_values() {
        assert_eq!(ChannelType::try_from(3), Ok(ChannelType::GroupDm));
        assert_eq!(u8::from(ChannelType::GroupDm), 3);
        assert_eq!(ChannelType::try_from(1), Ok(ChannelType::Dm));
        assert_eq!(ChannelType::try_from(4), Ok(ChannelType::GuildCategory));
        assert_eq!(ChannelType::try_from(11), Ok(ChannelType::PublicThread));
    }

    #[test]
    fn only_the_three_thread_types_are_threads() {
        assert!(ChannelType::AnnouncementThread.is_thread());
        assert!(ChannelType::PublicThread.is_thread());
        assert!(ChannelType::PrivateThread.is_thread());
        assert!(!ChannelType::GuildCategory.is_thread());
        assert!(!ChannelType::Dm.is_thread());
    }

    #[test]
    fn an_unsupported_channel_type_is_named_with_its_value() {
        assert_eq!(ChannelType::try_from(255), Err(UnknownChannelType(255)));
        assert_eq!(UnknownChannelType(255).to_string(), "unsupported channel type 255");
    }
}
