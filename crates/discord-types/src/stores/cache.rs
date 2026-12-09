use crate::shared::ids::{GuildId, UserId};

pub fn member_key(guild: GuildId, user: UserId) -> String {
    format!("{:020}:{:020}", guild.get(), user.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_key_is_the_guild_then_the_user_zero_padded() {
        assert_eq!(
            member_key(GuildId::new(1), UserId::new(390884143749136386)),
            "00000000000000000001:00390884143749136386"
        );
        assert_eq!(
            member_key(GuildId::new(390884143749136386), UserId::new(1)),
            "00390884143749136386:00000000000000000001"
        );
    }
}
