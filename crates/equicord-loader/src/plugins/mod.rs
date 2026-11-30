pub mod build_expiry;
#[cfg(windows)]
pub mod devtools;
pub mod notrack;

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Plugin {
    pub name: &'static str,
    pub description: &'static str,
    pub key: &'static str,
    pub restart_needed: bool,
    pub required: bool,
    pub enabled_by_default: bool,
}

impl Plugin {
    pub fn enabled(&self) -> bool {
        self.required || crate::api::settings_model::get_or(self.key, self.enabled_by_default)
    }
}

#[cfg(windows)]
pub static PLUGINS: [Plugin; 3] = [notrack::PLUGIN, devtools::PLUGIN, build_expiry::PLUGIN];
