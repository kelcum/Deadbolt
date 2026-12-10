#[cfg(windows)]
use std::ffi::c_void;
use std::ffi::OsString;
use std::io::Read;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStringExt;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::Mutex;

use super::{MUTED, YELLOW};
use crate::api::notifications;
use crate::api::settings_model::{self, Literal, TOGGLES};
use crate::components::gpui::{intern, Div, Gpui, Variant};
use crate::log;
use crate::patches::themes;
use crate::plugins;

#[cfg(windows)]
#[repr(C)]
struct OpenFileName {
    size: u32,
    owner: *mut c_void,
    instance: *mut c_void,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom_filter: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_file_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    file_extension: u16,
    default_ext: *const u16,
    custom_data: isize,
    hook: *const c_void,
    template_name: *const u16,
    reserved: *mut c_void,
    reserved_flags: u32,
    flags_ex: u32,
}

#[cfg(windows)]
#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(dialog: *mut OpenFileName) -> i32;
    fn GetSaveFileNameW(dialog: *mut OpenFileName) -> i32;
}

#[cfg(windows)]
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, model: u32) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(time: *mut [u16; 8]);
}

#[cfg(windows)]
const OFN_OVERWRITEPROMPT: u32 = 0x2;
#[cfg(windows)]
const OFN_NOCHANGEDIR: u32 = 0x8;
#[cfg(windows)]
const OFN_PATHMUSTEXIST: u32 = 0x800;
#[cfg(windows)]
const OFN_FILEMUSTEXIST: u32 = 0x1000;
#[cfg(windows)]
const OFN_EXPLORER: u32 = 0x80000;

static STATUS: Mutex<Option<&'static str>> = Mutex::new(None);

#[cfg(windows)]
fn pick(save: Option<&str>) -> Option<PathBuf> {
    let filter: Vec<u16> = "JSON\0*.json\0\0".encode_utf16().collect();
    let extension = crate::utils::sys::wide("json");
    let mut file = [0u16; 1024];
    if let Some(kind) = save {
        let mut time = [0u16; 8];
        // SAFETY: SYSTEMTIME is eight u16 fields.
        unsafe { GetLocalTime(&mut time) };
        let name = format!(
            "equicord-{kind}-backup-{:04}-{:02}-{:02}.json",
            time[0], time[1], time[3]
        );
        for (slot, unit) in file.iter_mut().zip(name.encode_utf16()) {
            *slot = unit;
        }
    }
    // Desktop Equicord keeps its settings.json here.
    let initial: Option<Vec<u16>> = std::env::var_os("APPDATA")
        .map(|dir| PathBuf::from(dir).join("Equicord").join("settings"))
        .filter(|dir| save.is_none() && dir.is_dir())
        .map(crate::utils::sys::wide);
    // SAFETY: all-zero is a valid OPENFILENAMEW (null pointers, no flags).
    let mut dialog: OpenFileName = unsafe { std::mem::zeroed() };
    dialog.size = size_of::<OpenFileName>() as u32;
    dialog.filter = filter.as_ptr();
    dialog.file = file.as_mut_ptr();
    dialog.max_file = file.len() as u32;
    dialog.initial_dir = initial.as_ref().map_or(std::ptr::null(), |dir| dir.as_ptr());
    dialog.default_ext = extension.as_ptr();
    dialog.flags = OFN_EXPLORER
        | OFN_NOCHANGEDIR
        | OFN_PATHMUSTEXIST
        | if save.is_some() {
            OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST
        };
    // SAFETY: every buffer the dialog points at outlives the modal call.
    let picked = unsafe {
        CoInitializeEx(std::ptr::null_mut(), 0x2);
        if save.is_some() {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    };
    let len = file.iter().position(|&unit| unit == 0).unwrap_or(file.len());
    (picked != 0).then(|| PathBuf::from(OsString::from_wide(&file[..len])))
}

#[cfg(target_os = "linux")]
fn pick(save: Option<&str>) -> Option<PathBuf> {
    let mut dialog = std::process::Command::new("zenity");
    dialog
        .env_remove("LD_PRELOAD")
        .args(["--file-selection", "--file-filter=JSON | *.json"]);
    if let Some(kind) = save {
        let date = std::process::Command::new("date")
            .env_remove("LD_PRELOAD")
            .arg("+%F")
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .unwrap_or_default();
        dialog
            .args(["--save", "--confirm-overwrite"])
            .arg(format!("--filename=equicord-{kind}-backup-{date}.json"));
    } else if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|dir| dir.join("Equicord").join("settings"))
        .filter(|dir| dir.is_dir())
    {
        dialog.arg(format!("--filename={}/", dir.display()));
    }
    let output = match dialog.output() {
        Ok(output) => output,
        Err(err) => {
            report(format!("Could not open the file picker (zenity): {err}"));
            return None;
        }
    };
    let path = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    (output.status.success() && !path.is_empty()).then(|| PathBuf::from(OsString::from_vec(path.to_vec())))
}

fn report(status: String) -> &'static str {
    log(&format!("settings: {status}"));
    let status = intern(status);
    if let Ok(mut slot) = STATUS.lock() {
        *slot = Some(status);
    }
    status
}

const THEME_LISTS: [&str; 3] = [themes::ENABLED_KEY, themes::LINKS_KEY, themes::ENABLED_LINKS_KEY];
static NO_THEMES: serde_json::Value = serde_json::Value::Array(Vec::new());

// Parsed JSON takes many times the file's size in memory.
pub(super) const IMPORT_LIMIT: u64 = 8 << 20;

// The dialogs pump messages, so they run off the GPUI thread.
// Plugins covers the plugin settings, All adds the top-level toggles.
#[derive(Clone, Copy)]
pub(super) enum Scope {
    All,
    Plugins,
}

pub(super) fn keys(scope: Scope) -> impl Iterator<Item = (String, Literal)> {
    let (toggles, lists) = match scope {
        Scope::All => (TOGGLES.as_slice(), THEME_LISTS.as_slice()),
        Scope::Plugins => (&[][..], &[][..]),
    };
    toggles
        .iter()
        .map(|t| (t.key.to_owned(), Literal::Bool(t.default)))
        .chain(lists.iter().map(|key| (key.to_string(), Literal::Json(&NO_THEMES))))
        .chain(plugins::setting_keys())
}

fn import_all(_: &'static str) {
    import_settings(Scope::All);
}

fn import_plugins(_: &'static str) {
    import_settings(Scope::Plugins);
}

fn export_all(_: &'static str) {
    export_settings(Scope::All);
}

fn export_plugins(_: &'static str) {
    export_settings(Scope::Plugins);
}

fn import_settings(scope: Scope) {
    std::thread::spawn(move || {
        let Some(path) = pick(None) else { return };
        let mut bytes = Vec::new();
        let json = std::fs::File::open(&path)
            .and_then(|file| file.take(IMPORT_LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|err| err.to_string())
            .and_then(|read| match read as u64 > IMPORT_LIMIT {
                true => Err("that file is too large to be a settings backup".to_owned()),
                false => serde_json::from_slice(&bytes).map_err(|err| err.to_string()),
            });
        let imported = json.and_then(|json| settings_model::import(&json, keys(scope)).map_err(|err| err.to_string()));
        match imported {
            Ok(0) => notifications::show(report(
                "Failed to import settings: That file has no Equicord settings.".to_owned(),
            )),
            Ok(count) => {
                report(format!("Imported {count} settings."));
                notifications::show("Settings successfully imported. Restart to apply changes!");
            }
            Err(err) => notifications::show(report(format!("Failed to import settings: {err}"))),
        }
    });
}

fn export_settings(scope: Scope) {
    std::thread::spawn(move || {
        if let Err(unknown) = settings_model::known() {
            report(unknown.to_owned());
            return;
        }
        let name = match scope {
            Scope::All => "all",
            Scope::Plugins => "plugins",
        };
        let Some(path) = pick(Some(name)) else {
            return;
        };
        let text = serde_json::to_string_pretty(&settings_model::export(keys(scope))).unwrap_or_default();
        match std::fs::write(&path, text) {
            Ok(()) => {
                report(format!("Exported to {}.", path.display()));
            }
            Err(err) => {
                report(format!("Export failed: {err}"));
                notifications::show("Failed to export settings, check console");
            }
        }
    });
}

pub fn render(g: &Gpui) -> Div {
    let status = STATUS.lock().ok().and_then(|status| *status);
    let row = || {
        g.style(g.flex(g.div()), |style| {
            style.px::<2>(style.layout.gap, 8.0);
            style.put(style.layout.flex_wrap, 1u8);
        })
    };
    let mut page = g.child(
        g.stack(16.0),
        g.text_block(
            "Backup & Restore",
            "Import and export your Equicord settings as a JSON file. This allows you to easily transfer your settings to another device, or recover them after reinstalling Equicord or Discord.",
        ),
    );
    let warning = g.rich_text(
        &[(
            "Importing a settings file will overwrite your current settings. Make sure to export a backup first if you want to keep your current configuration.",
            None,
        )],
        14.0,
        YELLOW,
        |_| {},
    );
    page = g.child(page, g.notice("icons/Warning.svg", YELLOW, warning));
    page = g.child(page, g.text_block("What's included in a backup", "• Plugin Settings"));
    page = g.child(page, g.divider());
    page = g.child(
        page,
        g.text_block(
            "Import Settings",
            "Select a previously exported settings file to restore your configuration. This will replace all your current settings with the ones from the backup.",
        ),
    );
    let import = g.button_for(
        row(),
        "Import All Settings",
        "Import All Settings",
        Variant::Secondary,
        import_all,
    );
    page = g.child(
        page,
        g.button_for(
            import,
            "Import Plugins",
            "Import Plugins",
            Variant::Primary,
            import_plugins,
        ),
    );
    page = g.child(page, g.divider());
    page = g.child(
        page,
        g.text_block(
            "Export Settings",
            "Download your current settings as a backup file. You can export everything at once, or choose to export only specific parts of your configuration.",
        ),
    );
    let export = g.button_for(
        row(),
        "Export All Settings",
        "Export All Settings",
        Variant::Secondary,
        export_all,
    );
    page = g.child(
        page,
        g.button_for(
            export,
            "Export Plugins",
            "Export Plugins",
            Variant::Primary,
            export_plugins,
        ),
    );
    if let Some(status) = status {
        page = g.child(page, g.text(status, 14.0, 0.0, MUTED));
    }
    g.center(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_all_scope_holds_the_top_level_toggles_and_theme_lists() {
        let all: Vec<String> = keys(Scope::All).map(|(key, _)| key).collect();
        let plugins: Vec<String> = keys(Scope::Plugins).map(|(key, _)| key).collect();
        for toggle in &TOGGLES {
            assert!(all.iter().any(|key| key == toggle.key), "{}", toggle.key);
        }
        assert_eq!(all[TOGGLES.len()..TOGGLES.len() + 3], THEME_LISTS);
        assert_eq!(all[TOGGLES.len() + 3..], plugins[..]);
    }
}
