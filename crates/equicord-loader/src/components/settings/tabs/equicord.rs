#[cfg(windows)]
use std::ffi::c_void;
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

use std::sync::atomic::{AtomicBool, Ordering};

use super::plugins::intern;
use crate::api::{badges, commands, extensions, notices, notifications, recognition, settings_model, styles};
use crate::components::artwork;
use crate::components::gpui::{Choice, Div, Gpui, SharedString};
use crate::patches::relaunch;
use crate::{home, log, plugins};

const HASH: &str = env!("EQUICORD_GIT_HASH");
const SURFACE: [f32; 4] = [0.65, 0.08, 0.52, 0.05];
const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.86, 1.0];

static RESTART: AtomicBool = AtomicBool::new(false);

fn set_restartable(key: &'static str, value: bool) {
    settings_model::set(key, value);
    RESTART.store(true, Ordering::Relaxed);
}

use crate::api::settings_model::ANALYTICS;
#[cfg(windows)]
use crate::api::settings_model::CTRL_Q;

#[cfg(windows)]
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        window: *mut c_void,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> isize;
}

#[cfg(windows)]
pub(super) fn open(target: &OsStr) {
    let target: Vec<u16> = target.encode_wide().chain([0]).collect();
    // ShellExecute can pump window messages. Keep it outside the GPUI callback.
    std::thread::spawn(move || {
        let empty = std::ptr::null();
        // SAFETY: target remains a null-terminated folder or HTTPS URL through the call.
        let result = unsafe { ShellExecuteW(std::ptr::null_mut(), empty, target.as_ptr(), empty, empty, 1) };
        if result <= 32 {
            log(&format!("settings: opening target failed ({result})"));
        }
    });
}

#[cfg(target_os = "linux")]
pub(super) fn open(target: &OsStr) {
    let mut command = std::process::Command::new("xdg-open");
    command.arg(target).env_remove("LD_PRELOAD");
    std::thread::spawn(move || {
        if let Err(error) = command.status() {
            log(&format!("settings: opening target failed: {error}"));
        }
    });
}

#[cfg(target_os = "macos")]
pub(super) fn open(target: &OsStr) {
    let mut command = std::process::Command::new("/usr/bin/open");
    command.arg(target).env_remove("DYLD_INSERT_LIBRARIES");
    std::thread::spawn(move || {
        if let Err(error) = command.status() {
            log(&format!("settings: opening target failed: {error}"));
        }
    });
}

fn open_settings_folder() {
    let path = home().join("settings");
    match std::fs::create_dir_all(&path) {
        Ok(()) => open(path.as_os_str()),
        Err(error) => log(&format!("settings: {error}")),
    }
}

fn open_source() {
    open(OsStr::new("https://github.com/Equicord/Equicord-2"));
}

fn donate() {
    open(OsStr::new("https://github.com/sponsors/thororen1234"));
}

fn invite() {
    open(OsStr::new("https://discord.gg/wKgT9j2xfN"));
}

fn contributors() {
    open(OsStr::new("https://github.com/Equicord/Equicord/graphs/contributors"));
}

fn clear_notification_log(_: &'static str) {
    notifications::clear_log();
}

fn dismiss_top_notice(_: &'static str) {
    let _ = notices::pop();
}

fn send_test_toast(_: &'static str) {
    notifications::show_rich(&serde_json::json!({
        "title": "Equicord",
        "body": "Live Mana Toast notifications are working!",
        "noPersist": false,
    }));
}

fn copy_debug_info(_: &'static str) {
    let Ok(info) = plugins::natives::call("getDebugInfo", &serde_json::json!([])) else {
        notifications::show_with_kind("Debug info is unavailable.", 2);
        return;
    };
    let summary = info["summary"].as_str().unwrap_or("Equicord Debug Info");
    let enabled: Vec<&str> = info["enabledPlugins"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let full = format!("{summary}\nEnabled ({}): {}", enabled.len(), enabled.join(", "));
    let _ = plugins::natives::call("copyToClipboard", &serde_json::json!([full]));
    notifications::show_with_kind("Copied Equicord debug info to clipboard!", 1);
}

#[cfg(any(windows, target_os = "macos"))]
fn toggle_devtools(_: &'static str) {
    if plugins::devtools::toggle() {
        notifications::show_with_kind("Toggled Phoenix DevTools.", 1);
    } else {
        notifications::show_with_kind("Enable the DevTools plugin first.", 2);
    }
}

fn set_log_limit(val: &'static str) {
    if let Ok(n) = val.parse::<u64>() {
        settings_model::put("notifications.logLimit", serde_json::json!(n));
    }
}

fn toggle_ui_element(token: &'static str, shown: bool) {
    let mut parts = token.splitn(3, '\x1f');
    if let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) {
        extensions::set_hidden(slot, owner, id, !shown);
    }
}

fn toggle_quick_css(_: &'static str, enabled: bool) {
    settings_model::set("useQuickCss", enabled);
}

fn open_quick_css() {
    let path = styles::quick_css_file_path();
    if !path.exists() {
        let _ = styles::set_quick_css(
            "/* Equicord QuickCSS — CSS variables like --background-primary and --brand-500 apply live. */\n:root {\n}\n",
        );
    }
    open(path.as_os_str());
}

const LOG_LIMIT_CHOICES: [Choice; 6] = [
    Choice {
        label: "Disabled (0)",
        value: "0",
        icon: None,
    },
    Choice {
        label: "25 entries",
        value: "25",
        icon: None,
    },
    Choice {
        label: "50 entries (Default)",
        value: "50",
        icon: None,
    },
    Choice {
        label: "75 entries",
        value: "75",
        icon: None,
    },
    Choice {
        label: "100 entries",
        value: "100",
        icon: None,
    },
    Choice {
        label: "Unlimited (200)",
        value: "200",
        icon: None,
    },
];

pub fn render(g: &Gpui) -> Div {
    let text = |title, description| g.heading(&SharedString::new(title), &SharedString::new(description));
    let flags = recognition::flags();
    let equicord_donor = flags & recognition::EQUICORD_DONOR != 0;
    let vencord_donor = flags & recognition::VENCORD_DONOR != 0;
    let donor = equicord_donor || vencord_donor;
    let (mascot, color) = if vencord_donor {
        (artwork::VENCORD_EMOJI, [0.945, 0.74, 0.72, 1.0])
    } else {
        (artwork::DONOR_EMOJI, [0.63, 0.07, 0.14, 1.0])
    };
    let support = g.recognition_card(artwork::DONATIONS, mascot, 148.0, color);
    let support = if donor {
        let description = match (equicord_donor, vencord_donor) {
            (true, true) => "Equicord and Vencord users can see your donor badges. Manage Equicord perks in its server or contact @vending.machine about your Vencord badge.",
            (false, true) => "All Vencord users can see your badge! You can manage your perks by messaging @vending.machine.",
            _ => "All Equicord users can see your badge! You can manage your perks by making a ticket in Equicord's server.",
        };
        let support = g.child(support, g.card_text("Donations", 14.0, false, vencord_donor));
        let support = g.child(
            support,
            g.card_text("Thank you for donating!", 16.0, true, vencord_donor),
        );
        g.child(support, g.card_text(description, 14.0, false, vencord_donor))
    } else {
        let support = g.child(support, g.card_text("Support the Project", 16.0, true, false));
        g.child(
            support,
            g.card_text(
                "Please consider supporting the development of Equicord by donating!",
                14.0,
                false,
                false,
            ),
        )
    };
    let support = g.child(
        support,
        g.action_row(
            false,
            None,
            &[
                ("\u{2003}\u{2002}Donate", "icons/HeartOutline.svg", 47.0, donate),
                ("Invite\u{2002}\u{2003}", "icons/LinkExternalSmall.svg", 37.0, invite),
            ],
        ),
    );

    let actions = g.stack(10.0);
    let actions = g.child(actions, text(
        "Quick Actions",
        "Common actions you might want to perform. These shortcuts give you quick access to frequently used features without navigating through menus.",
    ));
    let action_card = g.card(0.0, 3.0, [0.65, 0.08, 0.52, 0.05], true);
    let action_row = g.action_row(
        true,
        None,
        &[
            (
                "\u{2003}\u{2002}Relaunch Discord",
                artwork::RESTART,
                101.0,
                relaunch::request,
            ),
            (
                "\u{2003}\u{2002}Edit QuickCSS",
                "icons/Pencil.svg",
                88.0,
                open_quick_css,
            ),
            (
                "\u{2003}\u{2002}Open Settings Folder",
                artwork::FOLDER,
                120.0,
                open_settings_folder,
            ),
            ("\u{2003}\u{2002}View Source Code", artwork::GITHUB, 107.0, open_source),
        ],
    );
    let actions = g.child(actions, g.child(action_card, action_row));

    let client = g.stack(16.0);
    let client = g.child(client, text(
        "Client Settings",
        "Configure how Equicord behaves and integrates with Discord. These settings affect the Discord client's appearance and behavior.",
    ));
    let analytics = g.form_switch(
        ANALYTICS.key,
        ANALYTICS.label,
        "Block Discord's tracking analytics.",
        settings_model::get(ANALYTICS.key),
        false,
        set_restartable,
    );
    let mut client = g.child(client, analytics);
    client = g.child(
        client,
        g.form_switch(
            "useQuickCss",
            "Enable Custom CSS",
            "Apply your QuickCSS stylesheet and color variables live.",
            settings_model::get("useQuickCss"),
            false,
            toggle_quick_css,
        ),
    );
    #[cfg(windows)]
    {
        client = g.child(
            client,
            g.form_switch(
                CTRL_Q.key,
                CTRL_Q.label,
                "Alternative to Alt+F4.",
                settings_model::get(CTRL_Q.key),
                false,
                set_restartable,
            ),
        );
    }
    if RESTART.load(Ordering::Relaxed) {
        let banner = g.child(
            g.card(6.0, 12.0, SURFACE, true),
            g.text("Restart required to apply client settings.", 16.0, 600.0, TEXT),
        );
        let banner = g.child(banner, g.button(g.div(), "Restart Now", 0, relaunch::request));
        client = g.child(client, banner);
    }
    let short_hash = HASH.get(..7).unwrap_or(HASH);
    let enabled_count = plugins::all().iter().filter(|p| p.enabled()).count();
    let cmd_count = commands::list().as_array().map_or(0, Vec::len);
    let ext_count = extensions::total_count();
    let badge_count = badges::list_plugin_badges().as_array().map_or(0, Vec::len);
    let style_count = styles::list_styles().as_array().map_or(0, Vec::len);
    let build_line = intern(format!(
        "Equicord {} ({}) • {} {} • {}/{} plugins enabled",
        env!("CARGO_PKG_VERSION"),
        if short_hash.is_empty() { "dev" } else { short_hash },
        std::env::consts::OS,
        std::env::consts::ARCH,
        enabled_count,
        plugins::all().len(),
    ));
    let runtime_line = intern(format!(
        "Active runtime: {cmd_count} slash commands • {ext_count} UI elements • {badge_count} badges • {style_count} styles",
    ));
    let build_card = g.child(
        g.child(
            g.child(
                g.card(6.0, 12.0, SURFACE, true),
                g.text("Support & Build Info", 16.0, 600.0, TEXT),
            ),
            g.text(build_line, 14.0, 0.0, MUTED),
        ),
        g.text(runtime_line, 12.0, 0.0, MUTED),
    );
    let mut build_actions = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 8.0);
    });
    build_actions = g.child(
        build_actions,
        g.button_for(g.div(), "eq-copy-debug", "Copy Debug Info", 1, copy_debug_info),
    );
    #[cfg(any(windows, target_os = "macos"))]
    {
        build_actions = g.child(
            build_actions,
            g.button_for(g.div(), "eq-toggle-devtools", "Toggle DevTools", 1, toggle_devtools),
        );
    }
    let build_card = g.child(build_card, build_actions);
    let content = g.child(g.stack(16.0), support);
    let content = if flags & recognition::CONTRIBUTOR != 0 {
        let card = g.recognition_card(
            artwork::CONTRIBUTIONS,
            artwork::CONTRIBUTOR_EMOJI,
            138.0,
            [0.112, 0.74, 0.73, 1.0],
        );
        let card = g.child(card, g.card_text("Contributions", 14.0, false, true));
        let card = g.child(card, g.card_text("Thank you for contributing!", 16.0, true, true));
        let card = g.child(
            card,
            g.card_text(
                "Since you've contributed to Equicord, you have a contributor badge.",
                14.0,
                false,
                true,
            ),
        );
        let card = g.child(
            card,
            g.action_row(
                false,
                Some([0.10, 0.15, 0.10, 0.7]),
                &[(
                    "\u{2003}\u{2002}View Equicord contributors",
                    artwork::GITHUB,
                    151.0,
                    contributors,
                )],
            ),
        );
        g.child(content, card)
    } else {
        content
    };
    let content = g.child(content, actions);
    let content = g.child(content, g.divider());
    let content = g.child(content, client);

    // Active Notice banner (if any plugin posted via equicord.notices.show)
    let mut content = content;
    if let Some(current) = notices::current() {
        let kind = current["type"].as_str().unwrap_or("GENERIC");
        let msg = current["message"].as_str().unwrap_or("Notice").to_owned();
        let btn = current["buttonText"].as_str().unwrap_or("Dismiss").to_owned();
        let notice_card = g.child(
            g.child(
                g.card(6.0, 12.0, SURFACE, true),
                g.text(intern(format!("Active Notice ({kind})")), 16.0, 600.0, TEXT),
            ),
            g.text(intern(msg), 14.0, 0.0, MUTED),
        );
        let notice_card = g.child(
            notice_card,
            g.button_for(g.div(), "eq-dismiss-notice", intern(btn), 1, dismiss_top_notice),
        );
        content = g.child(content, notice_card);
    }

    // Notification Settings (log limit + live test toast)
    let cur_limit = settings_model::value("notifications.logLimit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50);
    let cur_limit_str = intern(cur_limit.to_string());
    let notif_settings = g.child(
        g.child(
            g.card(8.0, 12.0, SURFACE, true),
            g.text("Notification Settings", 16.0, 600.0, TEXT),
        ),
        g.text(
            "Configure how many notifications are kept in the log and test live Phoenix Mana toasts.",
            14.0,
            0.0,
            MUTED,
        ),
    );
    let notif_settings = g.child(
        notif_settings,
        g.select(
            "eq-notif-log-limit",
            &LOG_LIMIT_CHOICES,
            cur_limit_str,
            false,
            set_log_limit,
        ),
    );
    let notif_settings = g.child(
        notif_settings,
        g.button_for(g.div(), "eq-test-toast", "Send Test Toast", 1, send_test_toast),
    );
    content = g.child(content, notif_settings);

    // Persistent Notification Log viewer (matching Equicord's Notification Log)
    let log_val = notifications::log_entries();
    let entries = log_val.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut notif_card = g.child(
        g.card(6.0, 12.0, SURFACE, true),
        g.text(
            intern(format!("Notification Log ({})", entries.len())),
            16.0,
            600.0,
            TEXT,
        ),
    );
    if entries.is_empty() {
        notif_card = g.child(notif_card, g.text("No notifications recorded yet.", 14.0, 0.0, MUTED));
    } else {
        for entry in entries.iter().take(5) {
            let title = entry["title"].as_str().unwrap_or("Equicord");
            let body = entry["body"].as_str().unwrap_or("");
            let line = if body.is_empty() {
                title.to_owned()
            } else {
                format!("{title}: {body}")
            };
            notif_card = g.child(notif_card, g.text(intern(line), 14.0, 0.0, MUTED));
        }
        if entries.len() > 5 {
            notif_card = g.child(
                notif_card,
                g.text(
                    intern(format!("+ {} more recorded notification(s)", entries.len() - 5)),
                    12.0,
                    0.0,
                    MUTED,
                ),
            );
        }
        notif_card = g.child(
            notif_card,
            g.button_for(
                g.div(),
                "eq-clear-notif-log",
                "Clear Notification Log",
                2,
                clear_notification_log,
            ),
        );
    }
    content = g.child(content, notif_card);

    // UI Elements Manager (toggle visibility of plugin-registered UI extensions)
    let all_exts = extensions::all_entries();
    let mut ui_card = g.child(
        g.card(8.0, 12.0, SURFACE, true),
        g.text(intern(format!("UI Elements ({})", all_exts.len())), 16.0, 600.0, TEXT),
    );
    if all_exts.is_empty() {
        ui_card = g.child(
            ui_card,
            g.text("No plugin UI elements currently registered.", 14.0, 0.0, MUTED),
        );
    } else {
        for ext in all_exts.iter().take(12) {
            let token = intern(format!("{}\x1f{}\x1f{}", ext.slot, ext.owner, ext.id));
            let shown = !extensions::is_hidden(&ext.slot, &ext.owner, &ext.id);
            let label = ext.meta["label"]
                .as_str()
                .or_else(|| ext.meta["tooltip"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&ext.id);
            let title = intern(format!("{} - {}", ext.owner, label));
            let desc = intern(format!("Slot: {}", ext.slot));
            ui_card = g.child(
                ui_card,
                g.form_switch(token, title, desc, shown, false, toggle_ui_element),
            );
        }
        if all_exts.len() > 12 {
            ui_card = g.child(
                ui_card,
                g.text(
                    intern(format!("+ {} more registered UI element(s)", all_exts.len() - 12)),
                    12.0,
                    0.0,
                    MUTED,
                ),
            );
        }
    }
    content = g.child(content, ui_card);

    g.center(g.child(content, build_card))
}
