use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Permissions(u64);

impl Permissions {
    pub const fn empty() -> Permissions {
        Permissions(0)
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
    }
}
