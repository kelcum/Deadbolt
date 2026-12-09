// Discord's permission rules: base from @everyone and the member's roles, then
// the channel's overwrites for @everyone, the member's roles and the member.

use discord_types::shared::ids::{GuildId, RoleId, UserId};
use discord_types::shared::permissions::{OverwriteType, Permissions};

pub struct Overwrite {
    pub id: u64,
    pub kind: OverwriteType,
    pub allow: Permissions,
    pub deny: Permissions,
}

pub fn guild(
    guild: GuildId,
    owner: bool,
    roles: &[RoleId],
    role_permissions: impl Fn(RoleId) -> Option<Permissions>,
) -> Permissions {
    if owner {
        return Permissions::all();
    }
    let everyone = role_permissions(RoleId::new(guild.get())).unwrap_or_default();
    let base = roles
        .iter()
        .filter_map(|role| role_permissions(*role))
        .fold(everyone, |base, role| base | role);
    if base.contains(Permissions::ADMINISTRATOR) {
        return Permissions::all();
    }
    base
}

pub fn channel(
    base: Permissions,
    guild: GuildId,
    user: UserId,
    roles: &[RoleId],
    overwrites: &[Overwrite],
) -> Permissions {
    if base.contains(Permissions::ADMINISTRATOR) {
        return Permissions::all();
    }
    let apply = |permissions: Permissions, allow: Permissions, deny: Permissions| permissions & !deny | allow;
    let mut permissions = base;
    if let Some(everyone) = overwrites
        .iter()
        .find(|overwrite| overwrite.kind == OverwriteType::Role && overwrite.id == guild.get())
    {
        permissions = apply(permissions, everyone.allow, everyone.deny);
    }
    let (allow, deny) = overwrites
        .iter()
        .filter(|overwrite| {
            overwrite.kind == OverwriteType::Role
                && overwrite.id != guild.get()
                && roles.contains(&RoleId::new(overwrite.id))
        })
        .fold(
            (Permissions::empty(), Permissions::empty()),
            |(allow, deny), overwrite| (allow | overwrite.allow, deny | overwrite.deny),
        );
    permissions = apply(permissions, allow, deny);
    if let Some(member) = overwrites
        .iter()
        .find(|overwrite| overwrite.kind == OverwriteType::Member && overwrite.id == user.get())
    {
        permissions = apply(permissions, member.allow, member.deny);
    }
    permissions
}

pub fn restrict(permissions: Permissions, timed_out: bool, in_channel: bool) -> Permissions {
    if permissions.contains(Permissions::ADMINISTRATOR) {
        return permissions;
    }
    let mut permissions = permissions;
    if timed_out {
        permissions = permissions & (Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY);
    }
    if !in_channel {
        return permissions;
    }
    if !permissions.contains(Permissions::VIEW_CHANNEL) {
        return Permissions::empty();
    }
    if !permissions.contains(Permissions::SEND_MESSAGES) {
        permissions = permissions
            & !(Permissions::SEND_TTS_MESSAGES
                | Permissions::MENTION_EVERYONE
                | Permissions::EMBED_LINKS
                | Permissions::ATTACH_FILES);
    }
    permissions
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUILD: GuildId = GuildId::new(100);
    const USER: UserId = UserId::new(390884143749136386);
    const MODS: RoleId = RoleId::new(200);
    const MUTED: RoleId = RoleId::new(300);

    fn bits(bits: u64) -> Permissions {
        Permissions::from_bits_retain(bits)
    }

    fn roles(role: RoleId) -> Option<Permissions> {
        match role.get() {
            100 => Some(bits(1 << 10 | 1 << 11 | 1 << 16)),
            200 => Some(bits(1 << 13)),
            300 => Some(bits(1 << 6)),
            _ => None,
        }
    }

    fn overwrite(id: u64, kind: OverwriteType, allow: u64, deny: u64) -> Overwrite {
        Overwrite {
            id,
            kind,
            allow: bits(allow),
            deny: bits(deny),
        }
    }

    #[test]
    fn the_base_is_everyone_with_the_member_roles() {
        assert_eq!(guild(GUILD, false, &[], roles), bits(0x10c00));
        assert_eq!(guild(GUILD, false, &[MODS], roles), bits(0x12c00));
        assert_eq!(guild(GUILD, false, &[MODS, RoleId::new(1)], roles), bits(0x12c00));
    }

    #[test]
    fn the_owner_and_administrators_get_everything() {
        assert_eq!(guild(GUILD, true, &[], |_| None), Permissions::all());
        let admin = |role: RoleId| (role == MODS).then_some(Permissions::ADMINISTRATOR);
        assert_eq!(guild(GUILD, false, &[MODS], admin), Permissions::all());
        let denied = [overwrite(GUILD.get(), OverwriteType::Role, 0, u64::MAX)];
        assert_eq!(
            channel(Permissions::all(), GUILD, USER, &[], &denied),
            Permissions::all()
        );
    }

    #[test]
    fn overwrites_apply_everyone_then_roles_then_the_member() {
        let base = bits(0x10c00);
        let overwrites = [
            overwrite(GUILD.get(), OverwriteType::Role, 0, 1 << 11 | 1 << 16),
            overwrite(MODS.get(), OverwriteType::Role, 1 << 11, 0),
            overwrite(MUTED.get(), OverwriteType::Role, 0, 1 << 11 | 1 << 16),
            overwrite(USER.get(), OverwriteType::Member, 1 << 16, 0),
        ];
        assert_eq!(channel(base, GUILD, USER, &[], &overwrites), bits(0x10400));
        assert_eq!(channel(base, GUILD, UserId::new(1), &[], &overwrites), bits(0x400));
        assert_eq!(channel(base, GUILD, UserId::new(1), &[MODS], &overwrites), bits(0xc00));
        assert_eq!(
            channel(base, GUILD, UserId::new(1), &[MODS, MUTED], &overwrites),
            bits(0xc00)
        );
    }

    #[test]
    fn a_member_overwrite_with_a_role_id_is_not_a_role_overwrite() {
        let overwrites = [overwrite(MODS.get(), OverwriteType::Member, 0, 1 << 10)];
        assert_eq!(channel(bits(0x400), GUILD, USER, &[MODS], &overwrites), bits(0x400));
    }

    #[test]
    fn a_timeout_leaves_viewing_and_history() {
        assert_eq!(restrict(bits(0x12c40), true, false), bits(0x10400));
        assert_eq!(restrict(Permissions::all(), true, true), Permissions::all());
    }

    #[test]
    fn no_view_means_nothing_in_a_channel_and_no_send_drops_what_needs_it() {
        assert_eq!(restrict(bits(1 << 11), false, true), Permissions::empty());
        assert_eq!(restrict(bits(1 << 11), false, false), bits(1 << 11));
        assert_eq!(restrict(bits(1 << 10 | 1 << 15 | 1 << 14), false, true), bits(1 << 10));
    }
}
