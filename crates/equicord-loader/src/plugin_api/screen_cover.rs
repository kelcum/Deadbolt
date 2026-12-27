use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::Mutex;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::api::settings_model;
use crate::components::gpui::{self, Gpui};
use crate::components::theme_engine;

const OWNERS: [&str; 2] = ["PanicHide", "AppLock"];
const TITLE_BAR: f32 = 32.0;
const ROUNDS: u32 = 200_000;

static COVERS: Mutex<[Option<Vec<String>>; 2]> = Mutex::new([None, None]);
static ROOTS: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

fn covers() -> std::sync::MutexGuard<'static, [Option<Vec<String>>; 2]> {
    COVERS.lock().unwrap_or_else(|e| e.into_inner())
}

fn available() -> bool {
    cfg!(all(target_arch = "x86_64", any(windows, target_os = "linux")))
        && crate::patches::middle_click_tweaks::keys_hooked()
        && theme_engine::root_hooked()
        && gpui::can_defer()
}

fn redraw(app: *mut c_void) {
    for &root in ROOTS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        Gpui::notify_view(app, root);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    gpui::surface_hooks::redraw_surfaces();
}

pub(crate) fn set(args: &Value) -> Result<Value, String> {
    let index = OWNERS
        .iter()
        .position(|owner| args[0] == *owner)
        .ok_or("Unknown screen cover")?;
    let lines = args[1].as_array().map(|lines| {
        lines
            .iter()
            .filter_map(Value::as_str)
            .take(6)
            .map(|line| line.chars().take(200).collect())
            .collect()
    });
    if lines.is_some() && !available() {
        return Ok(Value::Bool(false));
    }
    covers()[index] = lines;
    if super::notifications::on_app(redraw).is_ok() {
        super::notifications::wake();
    }
    Ok(Value::Bool(true))
}

fn active() -> Option<(usize, Vec<String>)> {
    covers().iter().enumerate().find_map(|(index, lines)| {
        let lines = lines.as_ref()?;
        settings_model::get(&format!("plugins.{}.enabled", OWNERS[index])).then(|| (index, lines.clone()))
    })
}

pub(crate) fn covering() -> bool {
    active().is_some()
}

pub(crate) fn render(element: *mut [u64; 4], window: *const u8, app: *mut c_void, size_at: usize, root: u64) {
    if window.is_null() || size_at == 0 || !gpui::is_ready() {
        return;
    }
    if root != 0 {
        ROOTS.lock().unwrap_or_else(|e| e.into_inner()).insert(root);
    }
    let Some((index, lines)) = active() else {
        return;
    };
    let [width, height] = unsafe { window.add(size_at).cast::<[f32; 2]>().read_unaligned() };
    let [width, height] = [width / gpui::zoom(), height / gpui::zoom() - TITLE_BAR];
    gpui::render_with_app(app, || {
        let g = Gpui;
        let mut layer = g.style(g.stack(14.0), |style| {
            style.px::<1>(style.layout.size, width);
            style.px::<1>(style.layout.size + 8, height);
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, TITLE_BAR);
            style.px::<1>(style.layout.inset + 24, 0.0);
            style.put(style.layout.align_items, 4u8);
            style.put(style.layout.justify_content, 4u8);
            style.background(if index == 0 {
                [0.0, 0.0, 0.925, 1.0]
            } else {
                [0.62, 0.06, 0.07, 1.0]
            });
        });
        for (at, line) in lines.iter().enumerate() {
            let size = if at == 0 { 25.0 } else { 14.0 };
            layer = g.child(layer, g.text(line, size, 0.0, [0.0, 0.0, 0.92, 1.0]));
        }
        let Some(layer) = g.deferred(g.block_mouse(layer)) else {
            return;
        };
        let full = [(u64::from(1.0f32.to_bits()) << 32) | 2; 2];
        let stack = g.style(g.stack(0.0), |style| style.put(style.layout.size, full));
        let stack = g.push_any(stack, unsafe { element.read() });
        g.into_any(g.push_any(stack, layer), element.cast());
    });
}

fn lock_file() -> std::path::PathBuf {
    crate::home().join("app-lock.json")
}

fn digest(salt: &str, password: &str) -> String {
    let mut hash = Sha256::digest(format!("{salt}{password}"));
    for _ in 0..ROUNDS {
        hash = Sha256::new()
            .chain_update(hash)
            .chain_update(salt)
            .chain_update(password)
            .finalize();
    }
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn credential() -> Option<(String, String)> {
    let saved: Value = serde_json::from_slice(&std::fs::read(lock_file()).ok()?).ok()?;
    Some((saved["salt"].as_str()?.to_owned(), saved["hash"].as_str()?.to_owned()))
}

fn matches(password: &Value) -> bool {
    credential().is_some_and(|(salt, hash)| {
        password
            .as_str()
            .is_some_and(|password| password.len() <= 128 && digest(&salt, password) == hash)
    })
}

pub(crate) fn lock_status(_: &Value) -> Result<Value, String> {
    Ok(json!({ "configured": credential().is_some(), "path": lock_file().display().to_string() }))
}

pub(crate) fn check_password(args: &Value) -> Result<Value, String> {
    Ok(Value::Bool(matches(&args[0])))
}

pub(crate) fn set_password(args: &Value) -> Result<Value, String> {
    if credential().is_some() && !matches(&args[0]) {
        return Ok(Value::Bool(false));
    }
    let file = lock_file();
    let Some(next) = args[1].as_str() else {
        return std::fs::remove_file(file)
            .map(|()| Value::Bool(true))
            .map_err(|err| format!("Could not remove the password: {}", err.kind()));
    };
    if !(8..=128).contains(&next.len()) || !next.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        return Err("Use 8 to 128 characters.".to_owned());
    }
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|err| err.to_string())?;
    let salt: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let saved = json!({ "salt": salt, "hash": digest(&salt, next) });
    std::fs::write(file, saved.to_string()).map_err(|err| format!("Could not save the password: {}", err.kind()))?;
    Ok(Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_only_while_its_plugin_is_on() {
        assert!(!covering());
        covers()[1] = Some(vec!["Deadbolt".to_owned()]);
        assert_eq!(covering(), settings_model::get("plugins.AppLock.enabled"));
        covers()[1] = None;
        assert!(!covering());
    }
}
