macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident($repr:ty), $error:ident, $what:literal { $($variant:ident = $value:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr($repr)]
        pub enum $name {
            $($variant = $value,)+
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $error(pub $repr);

        impl TryFrom<$repr> for $name {
            type Error = $error;

            fn try_from(value: $repr) -> Result<$name, $error> {
                match value {
                    $($value => Ok($name::$variant),)+
                    other => Err($error(other)),
                }
            }
        }

        impl From<$name> for $repr {
            fn from(value: $name) -> $repr {
                value as $repr
            }
        }

        impl std::fmt::Display for $error {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, concat!("unsupported ", $what, " {}"), self.0)
            }
        }

        impl std::error::Error for $error {}
    };
}

pub mod channel;
pub mod gateway;
pub mod ids;
pub mod media;
pub mod message;
pub mod permissions;
pub mod relationship;
pub mod routes;
