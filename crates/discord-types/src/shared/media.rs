use super::ids::UserId;

pub const CDN: &str = "https://cdn.discordapp.com";
pub const DEFAULT_AVATAR_COUNT: u64 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum ImageSize {
    Px64 = 64,
}

pub fn user_avatar(user: UserId, hash: &str, size: ImageSize) -> String {
    format!("{CDN}/avatars/{user}/{hash}.png?size={}", size as u16)
}

pub fn default_avatar(user: UserId) -> String {
    format!(
        "{CDN}/embed/avatars/{}.png",
        user.millis_since_discord_epoch() % DEFAULT_AVATAR_COUNT
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_avatar_is_its_hash_under_the_user_on_the_cdn() {
        assert_eq!(
            user_avatar(UserId::new(390884143749136386), "0123abcd", ImageSize::Px64),
            "https://cdn.discordapp.com/avatars/390884143749136386/0123abcd.png?size=64"
        );
    }

    #[test]
    fn the_default_avatar_is_picked_by_the_id_timestamp() {
        assert_eq!(
            default_avatar(UserId::new(390884143749136386)),
            "https://cdn.discordapp.com/embed/avatars/4.png"
        );
        assert_eq!(
            default_avatar(UserId::new(1)),
            "https://cdn.discordapp.com/embed/avatars/0.png"
        );
    }
}
