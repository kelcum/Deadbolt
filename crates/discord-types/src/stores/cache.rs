use crate::shared::ids::{GuildId, UserId};

pub fn member_key(guild: GuildId, user: UserId) -> String {
    format!("{:020}:{:020}", guild.get(), user.get())
}

pub fn guild_key(guild: GuildId) -> String {
    format!("{:020}", guild.get())
}

// The keys of a guild's rows in a table keyed by guild and id sort between these two.
pub fn guild_rows(guild: GuildId) -> (String, String) {
    let key = guild_key(guild);
    (format!("{key}:"), format!("{key};"))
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

    #[test]
    fn a_guild_key_is_the_guild_zero_padded_and_its_rows_sort_after_it() {
        let guild = GuildId::new(1);
        assert_eq!(guild_key(guild), "00000000000000000001");
        let (start, end) = guild_rows(guild);
        let member = member_key(guild, UserId::new(390884143749136386));
        assert!(start < member && member < end);
        let other = member_key(GuildId::new(2), UserId::new(1));
        assert!(other > end);
        assert!(guild_key(guild) < start);
    }
}
