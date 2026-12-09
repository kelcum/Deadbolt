// Must precede the plugin modules so they can use it.
macro_rules! define_plugin {
    ($($field:ident: $value:expr),* $(,)?) => {
        $crate::plugins::Plugin { $($field: $value,)* ..$crate::plugins::Plugin::DEFAULT }
    };
}

pub mod build_expiry;
#[cfg(windows)]
pub mod devtools;
pub mod natives;
pub mod notrack;

use std::sync::RwLock;

use crate::api::settings_model::{Literal, Setting};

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
    pub tags: &'static [&'static str],
    pub restart_needed: bool,
    pub required: bool,
    pub enabled_by_default: bool,
    pub userplugin: bool,
    pub settings: &'static [Setting],
}

impl Plugin {
    pub const DEFAULT: Plugin = Plugin {
        name: "",
        description: "",
        authors: &[],
        tags: &[],
        restart_needed: false,
        required: false,
        enabled_by_default: false,
        userplugin: false,
        settings: &[],
    };

    pub fn key(&self) -> String {
        setting_key(self.name, "enabled")
    }

    pub fn enabled(&self) -> bool {
        self.required || crate::api::settings_model::get_or(&self.key(), self.enabled_by_default)
    }
}

pub fn setting_key(plugin: &str, key: &str) -> String {
    format!("plugins.{plugin}.{key}")
}

static PLUGINS: RwLock<Vec<&'static Plugin>> = RwLock::new(Vec::new());

pub fn register(plugin: &'static Plugin) {
    if let Ok(mut plugins) = PLUGINS.write() {
        match plugins.iter_mut().find(|other| other.name == plugin.name) {
            Some(slot) => *slot = plugin,
            None => plugins.push(plugin),
        }
    }
}

pub fn unregister(name: &str) {
    if let Ok(mut plugins) = PLUGINS.write() {
        plugins.retain(|plugin| plugin.name != name);
    }
}

pub fn all() -> Vec<&'static Plugin> {
    PLUGINS.read().map(|plugins| plugins.clone()).unwrap_or_default()
}

pub fn named(name: &str) -> Option<&'static Plugin> {
    PLUGINS.read().ok()?.iter().find(|plugin| plugin.name == name).copied()
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn setting_keys() -> Vec<(String, Literal)> {
    let mut keys = Vec::new();
    for plugin in all() {
        keys.push((plugin.key(), Literal::Bool(plugin.enabled())));
        keys.extend(
            plugin
                .settings
                .iter()
                .filter(|setting| setting.stored())
                .map(|setting| (setting.key.to_owned(), setting.default)),
        );
    }
    keys
}

pub fn register_native() {
    register(&notrack::PLUGIN);
    #[cfg(windows)]
    register(&devtools::PLUGIN);
    register(&build_expiry::PLUGIN);
}
