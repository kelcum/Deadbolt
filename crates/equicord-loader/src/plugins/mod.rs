// Must precede the plugin modules so they can use it.
macro_rules! define_plugin {
    ($($field:ident: $value:expr),* $(,)?) => {
        $crate::plugins::Plugin { $($field: $value,)* ..$crate::plugins::Plugin::DEFAULT }
    };
}

pub mod build_expiry;
pub mod devs;
#[cfg(windows)]
pub mod devtools;
pub mod notrack;

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Dev {
    pub name: &'static str,
    pub id: u64,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Plugin {
    pub name: &'static str,
    pub description: &'static str,
    pub authors: &'static [Dev],
    pub restart_needed: bool,
    pub required: bool,
    pub enabled_by_default: bool,
}

impl Plugin {
    pub const DEFAULT: Plugin = Plugin {
        name: "",
        description: "",
        authors: &[],
        restart_needed: false,
        required: false,
        enabled_by_default: false,
    };

    pub fn key(&self) -> String {
        format!("plugins.{}.enabled", self.name)
    }

    pub fn enabled(&self) -> bool {
        self.required || crate::api::settings_model::get_or(&self.key(), self.enabled_by_default)
    }
}

#[cfg(windows)]
pub static PLUGINS: [Plugin; 3] = [notrack::PLUGIN, devtools::PLUGIN, build_expiry::PLUGIN];
