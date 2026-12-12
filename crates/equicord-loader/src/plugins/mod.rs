// Must precede the plugin modules so they can use it.
macro_rules! define_plugin {
    ($( $(#[$attr:meta])* $field:ident: $value:expr),* $(,)?) => {
        $crate::plugins::Plugin { $( $(#[$attr])* $field: $value,)* ..$crate::plugins::Plugin::DEFAULT }
    };
}
pub(crate) use define_plugin;

pub mod build_expiry;
#[cfg(any(windows, target_os = "macos"))]
pub mod devtools;
#[cfg(windows)]
pub mod equicord_toolbox;
pub mod natives;
pub mod notrack;
pub mod settings;

use std::sync::RwLock;

use crate::api::settings_model::{Literal, Setting};
#[cfg(windows)]
use crate::plugin_api::header_bar::registry::{self, HeaderBarButtonData};

#[cfg(windows)]
pub struct ToolboxAction {
    pub label: &'static str,
    pub run: fn(),
}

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
    #[cfg(windows)]
    pub header_bar_button: Option<HeaderBarButtonData>,
    #[cfg(windows)]
    pub toolbox_actions: &'static [ToolboxAction],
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
        #[cfg(windows)]
        header_bar_button: None,
        #[cfg(windows)]
        toolbox_actions: &[],
    };

    pub fn key(&self) -> String {
        format!("plugins.{}.enabled", self.name)
    }

    pub fn enabled(&self) -> bool {
        self.required || crate::api::settings_model::get_or(&self.key(), self.enabled_by_default)
    }
}

static PLUGINS: RwLock<Vec<&'static Plugin>> = RwLock::new(Vec::new());

pub fn register(plugin: &'static Plugin) {
    if let Ok(mut plugins) = PLUGINS.write() {
        match plugins.iter_mut().find(|other| other.name == plugin.name) {
            Some(slot) => *slot = plugin,
            None => plugins.push(plugin),
        }
    }
    #[cfg(windows)]
    sync_header_bar(plugin);
}

pub fn unregister(name: &str) {
    if let Ok(mut plugins) = PLUGINS.write() {
        plugins.retain(|plugin| plugin.name != name);
    }
    #[cfg(windows)]
    registry::release(name);
}

#[cfg(windows)]
fn sync_header_bar(plugin: &'static Plugin) {
    if !plugin.enabled() {
        registry::release(plugin.name);
    } else if let Some(button) = plugin.header_bar_button {
        registry::add(plugin.name, button);
    }
}

#[cfg(windows)]
fn header_bar_setting_changed(key: &str) {
    if let Some(plugin) = key
        .strip_prefix("plugins.")
        .and_then(|name| name.strip_suffix(".enabled"))
        .and_then(|name| all().into_iter().find(|plugin| plugin.name == name))
    {
        sync_header_bar(plugin);
    }
}

pub fn all() -> Vec<&'static Plugin> {
    PLUGINS.read().map(|plugins| plugins.clone()).unwrap_or_default()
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
                .filter(|setting| !matches!(setting.default, Literal::Component))
                .map(|setting| (setting.key.to_owned(), setting.default)),
        );
    }
    keys
}

pub fn register_native() {
    natives::register_os();
    #[cfg(windows)]
    crate::api::settings_model::on_change(header_bar_setting_changed);
    register(&notrack::PLUGIN);
    settings::register();
    #[cfg(any(windows, target_os = "macos"))]
    register(&devtools::PLUGIN);
    #[cfg(windows)]
    equicord_toolbox::register();
    register(&build_expiry::PLUGIN);
    register(&crate::plugin_api::badges::plugin::PLUGIN);
}
