#[cfg(windows)]
use std::ffi::c_void;
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

use std::sync::atomic::{AtomicBool, Ordering};

use super::plugins::intern;
use crate::api::{notices, notifications, recognition, settings_model, styles};
use crate::components::artwork;
use crate::components::gpui::{open_custom_view_modal, redraw_view, Choice, Div, Gpui, SharedString, MODAL_SIZE_MD};
use crate::patches::relaunch;
use crate::{home, log};

const SURFACE: [f32; 4] = [0.65, 0.08, 0.52, 0.05];
const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.86, 1.0];
const BLUE: [f32; 4] = [0.60, 0.85, 0.65, 1.0];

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

fn set_log_limit(val: &'static str) {
    if let Ok(n) = val.parse::<u64>() {
        settings_model::put("notifications.logLimit", serde_json::json!(n));
    }
}

fn toggle_quick_css(_: &'static str, enabled: bool) {
    settings_model::set("useQuickCss", enabled);
}

fn open_quick_css() {
    let path = styles::quick_css_file_path();
    if !path.exists() {
        let _ = styles::set_quick_css(
            "/* Equicord QuickCSS. CSS variables like --background-primary and --brand-500 apply live. */\n:root {\n}\n",
        );
    }
    open(path.as_os_str());
}

fn open_settings_plugin(_: &'static str) {
    open_custom_view_modal("Settings", MODAL_SIZE_MD, super::plugins::modal);
}

fn clear_notification_log() {
    notifications::clear_log();
    let _ = redraw_view();
}

fn notification_log_modal(g: &Gpui, _: &'static str) -> Div {
    let entries = notifications::log_entries();
    let list = entries.as_array().map(Vec::as_slice).unwrap_or(&[]);
    if list.is_empty() {
        return g.text("No notifications recorded yet.", 14.0, 0.0, MUTED);
    }
    let mut body = g.stack(12.0);
    body = g.button(body, "Clear Notification Log", 2, clear_notification_log);
    let mut log = g.stack(8.0);
    for entry in list {
        let title = entry["title"].as_str().unwrap_or("Equicord");
        let mut card = g.child(
            g.card(4.0, 10.0, SURFACE, true),
            g.text(intern(title.to_owned()), 14.0, 600.0, TEXT),
        );
        if let Some(message) = entry["body"].as_str().filter(|text| !text.is_empty()) {
            card = g.child(card, g.text(intern(message.to_owned()), 13.0, 0.0, MUTED));
        }
        log = g.child(log, card);
    }
    #[cfg(windows)]
    {
        g.child(body, g.menu_scroll(log, "equicord-notification-log", 420.0))
    }
    #[cfg(not(windows))]
    {
        g.child(body, log)
    }
}

fn open_notification_log() {
    open_custom_view_modal("Notification Log", MODAL_SIZE_MD, notification_log_modal);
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
            (true, true) => "All Vencord users can see your Vencord donor badge, and Equicord users can see your Equicord donor badge. To change your Vencord donor badge, contact @vending.machine. For your Equicord donor badge, make a ticket in Equicord's server.",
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
    let actions = g.child(
        actions,
        text(
            "Quick Actions",
            "Common actions you might want to perform. These shortcuts give you quick access to frequently used features without navigating through menus.",
        ),
    );
    let action_card = g.card(0.0, 6.0, SURFACE, true);
    let action_grid = g.action_grid(
        3,
        &[
            (
                "\u{2003}\u{2002}Notification Log",
                "icons/Paper.svg",
                96.0,
                open_notification_log,
            ),
            (
                "\u{2003}\u{2002}Edit QuickCSS",
                artwork::PAINTBRUSH,
                88.0,
                open_quick_css,
            ),
            (
                "\u{2003}\u{2002}Relaunch Discord",
                artwork::RESTART,
                101.0,
                relaunch::request,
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
    let actions = g.child(actions, g.child(action_card, action_grid));

    let client = g.stack(16.0);
    let client = g.child(
        client,
        text(
            "Client Settings",
            "Configure how Equicord behaves and integrates with Discord. These settings affect the Discord client's appearance and behavior.",
        ),
    );
    let settings_hint = g.rich_text(
        &[
            (
                "You can customize where this settings section appears in Discord's settings menu by configuring the",
                None,
            ),
            ("Settings Plugin.", Some("Settings")),
        ],
        14.0,
        BLUE,
        open_settings_plugin,
    );
    let mut client = g.child(client, g.notice("icons/CircleInformation.svg", BLUE, settings_hint));
    client = g.child(
        client,
        g.switch_row(
            "useQuickCss",
            "Enable Custom CSS",
            "Apply your configured QuickCSS",
            settings_model::get("useQuickCss"),
            toggle_quick_css,
        ),
    );
    client = g.child(
        client,
        g.switch_row(
            ANALYTICS.key,
            ANALYTICS.label,
            "Block Discord's tracking analytics",
            settings_model::get(ANALYTICS.key),
            set_restartable,
        ),
    );
    #[cfg(windows)]
    {
        client = g.child(
            client,
            g.switch_row(
                CTRL_Q.key,
                CTRL_Q.label,
                "Alternative to Alt+F4",
                settings_model::get(CTRL_Q.key),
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
                "Since you've contributed to Equicord, you now have a cool new badge!",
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
                    "\u{2003}\u{2002}See what you've contributed to",
                    artwork::GITHUB,
                    176.0,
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
    let mut content = g.child(content, client);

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

    let cur_limit = settings_model::value("notifications.logLimit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50);
    let cur_limit_str = intern(cur_limit.to_string());
    let notif = g.stack(12.0);
    let notif = g.child(
        notif,
        text(
            "Notification Settings",
            "Configure how Equicord displays and logs notifications.",
        ),
    );
    let notif = g.child(notif, g.text("Notification Log Limit", 14.0, 600.0, TEXT));
    let notif = g.child(
        notif,
        g.select(
            "eq-notif-log-limit",
            &LOG_LIMIT_CHOICES,
            cur_limit_str,
            false,
            set_log_limit,
        ),
    );
    let notif = g.child(
        notif,
        g.button_for(g.div(), "eq-test-toast", "Send Test Notification", 1, send_test_toast),
    );
    content = g.child(content, g.divider());
    g.center(g.child(content, notif))
}
