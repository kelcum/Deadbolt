#[cfg(windows)]
use std::ffi::c_void;
use std::ffi::OsStr;

use crate::api::{recognition, settings_model};
use crate::components::artwork;
use crate::components::gpui::{Div, Gpui, Ink};
use crate::patches::relaunch;
use crate::{home, log};

#[cfg(windows)]
use crate::api::settings_model::CTRL_Q;
use crate::api::settings_model::{ANALYTICS, QUICK_CSS};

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
    let target = crate::utils::sys::wide(target);
    // ShellExecute can pump window messages. Keep it outside the GPUI callback.
    std::thread::spawn(move || {
        let empty = std::ptr::null();
        // SAFETY: target is a null-terminated UTF-16 string the closure owns, so it stays valid through the call.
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

pub fn render(g: &Gpui) -> Div {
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
    let ink = if vencord_donor { Ink::Dark } else { Ink::Light };
    let support = if donor {
        let description = match (equicord_donor, vencord_donor) {
            (true, true) => "Equicord and Vencord users can see your donor badges. Manage Equicord perks in its server or contact @vending.machine about your Vencord badge.",
            (false, true) => "All Vencord users can see your badge! You can manage your perks by messaging @vending.machine.",
            _ => "All Equicord users can see your badge! You can manage your perks by making a ticket in Equicord's server.",
        };
        let support = g.child(support, g.card_text("Donations", 13.0, false, ink));
        let support = g.child(support, g.card_text("Thank you for donating!", 16.0, true, ink));
        g.child(support, g.card_text(description, 13.0, false, ink))
    } else {
        let support = g.child(support, g.card_text("Support the Project", 16.0, true, Ink::Light));
        g.child(
            support,
            g.card_text(
                "Please consider supporting the development of Equicord by donating!",
                13.0,
                false,
                Ink::Light,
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
    let actions = g.child(actions, g.text_block(
        "Quick Actions",
        "Common actions you might want to perform. These shortcuts give you quick access to frequently used features without navigating through menus.",
    ));
    let action_card = g.card(0.0, 3.0, super::SURFACE, true);
    let action_row = g.action_row(
        true,
        None,
        &[
            (
                "\u{2003}\u{2002}Relaunch Discord",
                artwork::RESTART,
                109.0,
                relaunch::request,
            ),
            (
                "\u{2003}\u{2002}Open Settings Folder",
                artwork::FOLDER,
                129.0,
                open_settings_folder,
            ),
            ("\u{2003}\u{2002}View Source Code", artwork::GITHUB, 107.0, open_source),
        ],
    );
    let actions = g.child(actions, g.child(action_card, action_row));

    let client = g.stack(16.0);
    let client = g.child(client, g.text_block(
        "Client Settings",
        "Configure how Equicord behaves and integrates with Discord. These settings affect the Discord client's appearance and behavior.",
    ));
    let client = g.child(
        client,
        g.switch_row(
            QUICK_CSS.key,
            QUICK_CSS.label,
            "Apply your configured QuickCSS.",
            QUICK_CSS.get(),
            settings_model::set,
        ),
    );
    let analytics = g.switch_row(
        ANALYTICS.key,
        ANALYTICS.label,
        "Block Discord's tracking analytics.",
        ANALYTICS.get(),
        settings_model::set,
    );
    let client = g.child(client, analytics);
    #[cfg(windows)]
    let client = g.child(
        client,
        g.switch_row(
            CTRL_Q.key,
            CTRL_Q.label,
            "Alternative to Alt+F4.",
            CTRL_Q.get(),
            settings_model::set,
        ),
    );
    let content = g.child(g.stack(16.0), support);
    let content = if flags & recognition::CONTRIBUTOR != 0 {
        let card = g.recognition_card(
            artwork::CONTRIBUTIONS,
            artwork::CONTRIBUTOR_EMOJI,
            138.0,
            [0.112, 0.74, 0.73, 1.0],
        );
        let card = g.child(card, g.card_text("Contributions", 13.0, false, Ink::Dark));
        let card = g.child(card, g.card_text("Thank you for contributing!", 16.0, true, Ink::Dark));
        let card = g.child(
            card,
            g.card_text(
                "Since you've contributed to Equicord, you have a contributor badge.",
                13.0,
                false,
                Ink::Dark,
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
    g.center(g.child(content, client))
}
