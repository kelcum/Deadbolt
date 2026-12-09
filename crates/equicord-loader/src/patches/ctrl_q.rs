use crate::api::settings_model::{self, CTRL_Q};
use crate::utils::sys;

// Quits the same way the relaunch button does: WM_QUIT to Phoenix's UI thread.
pub fn install() {
    sys::on_hotkey(0x51, &[0x11], &[0x10, 0x12], |thread| {
        if !settings_model::get(CTRL_Q.key) {
            return;
        }
        if let Err(error) = sys::quit_thread(thread) {
            crate::log(&format!("ctrl+q: {error}"));
        }
    });
}
