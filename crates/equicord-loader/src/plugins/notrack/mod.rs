// Drops DNS lookups for Discord's dedicated telemetry hosts (Sentry, metrics)
// before a socket opens. Only dedicated analytics subdomains, never the shared API host.

use crate::api::settings_model::{Literal, Setting, ANALYTICS};
use crate::plugins::{devs, Plugin};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::install;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::install;

#[cfg_attr(not(windows), allow(dead_code))]
pub static PLUGIN: Plugin = define_plugin! {
    name: "NoTrack",
    description: "Block Discord's analytics and Sentry crash reporting.",
    authors: &[devs::CYN, devs::VEN, devs::NUCKYZ, devs::ARROW, devs::CRAMBER],
    required: true,
    settings: &[Setting {
        key: ANALYTICS.key,
        label: ANALYTICS.label,
        description: "",
        default: Literal::Bool(ANALYTICS.default),
        choices: &[],
        restart_needed: false,
        hidden: false,
    }],
};

fn is_analytics_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let under = |root: &str| host == root || host.ends_with(&[".", root].concat());
    under("sentry.io") || under("vibeyard.tools") || host == "science.discord.com"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_dedicated_analytics_hosts_are_blocked() {
        for host in ["sentry.io", "o123.ingest.sentry.io", "VIBEYARD.TOOLS.", "science.discord.com"] {
            assert!(is_analytics_host(host));
        }
        for host in ["discord.com", "gateway.discord.gg", "notsentry.io", "sentry.io.example.org"] {
            assert!(!is_analytics_host(host));
        }
    }
}
