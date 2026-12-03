use std::ffi::{c_void, OsString};
use std::io::Read;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::Mutex;

use crate::api::settings_model::{self, Literal, TOGGLES};
use crate::components::gpui::{Div, Gpui, SharedString};
use crate::log;
use crate::plugins;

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

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(dialog: *mut OpenFileName) -> i32;
    fn GetSaveFileNameW(dialog: *mut OpenFileName) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, model: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(time: *mut [u16; 8]);
}

const OFN_OVERWRITEPROMPT: u32 = 0x2;
const OFN_NOCHANGEDIR: u32 = 0x8;
const OFN_PATHMUSTEXIST: u32 = 0x800;
const OFN_FILEMUSTEXIST: u32 = 0x1000;
const OFN_EXPLORER: u32 = 0x80000;

static STATUS: Mutex<Option<&'static str>> = Mutex::new(None);

fn pick(save: bool) -> Option<PathBuf> {
    let filter: Vec<u16> = "JSON\0*.json\0\0".encode_utf16().collect();
    let extension: Vec<u16> = "json\0".encode_utf16().collect();
    let mut file = [0u16; 1024];
    if save {
        let mut time = [0u16; 8];
        // SAFETY: SYSTEMTIME is eight u16 fields.
        unsafe { GetLocalTime(&mut time) };
        let name = format!(
            "equicord-settings-backup-{:04}-{:02}-{:02}.json",
            time[0], time[1], time[3]
        );
        for (slot, unit) in file.iter_mut().zip(name.encode_utf16()) {
            *slot = unit;
        }
    }
    // Desktop Equicord keeps its settings.json here.
    let initial: Option<Vec<u16>> = std::env::var_os("APPDATA")
        .map(|dir| PathBuf::from(dir).join("Equicord").join("settings"))
        .filter(|dir| !save && dir.is_dir())
        .map(|dir| dir.as_os_str().encode_wide().chain([0]).collect());
    // SAFETY: all-zero is a valid OPENFILENAMEW (null pointers, no flags).
    let mut dialog: OpenFileName = unsafe { std::mem::zeroed() };
    dialog.size = size_of::<OpenFileName>() as u32;
    dialog.filter = filter.as_ptr();
    dialog.file = file.as_mut_ptr();
    dialog.max_file = file.len() as u32;
    dialog.initial_dir = initial.as_ref().map_or(std::ptr::null(), |dir| dir.as_ptr());
    dialog.default_ext = extension.as_ptr();
    dialog.flags =
        OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST };
    // SAFETY: every buffer the dialog points at outlives the modal call.
    let picked = unsafe {
        CoInitializeEx(std::ptr::null_mut(), 0x2);
        if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    };
    let len = file.iter().position(|&unit| unit == 0).unwrap_or(file.len());
    (picked != 0).then(|| PathBuf::from(OsString::from_wide(&file[..len])))
}

fn report(status: String) {
    log(&format!("settings: {status}"));
    if let Ok(mut slot) = STATUS.lock() {
        // Native text is borrowed for as long as Phoenix keeps the element.
        *slot = Some(Box::leak(status.into_boxed_str()));
    }
}

// Parsed JSON takes many times the file's size in memory.
const IMPORT_LIMIT: u64 = 8 << 20;

// The dialogs pump messages, so they run off the GPUI thread.
fn import_settings() {
    std::thread::spawn(|| {
        let Some(path) = pick(false) else { return };
        let mut bytes = Vec::new();
        let json = std::fs::File::open(&path)
            .and_then(|file| file.take(IMPORT_LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|err| err.to_string())
            .and_then(|read| match read as u64 > IMPORT_LIMIT {
                true => Err("that file is too large to be a settings backup".to_owned()),
                false => serde_json::from_slice(&bytes).map_err(|err| err.to_string()),
            });
        let keys = TOGGLES
            .iter()
            .map(|t| (t.key.to_owned(), Literal::Bool(t.default)))
            .chain(plugins::setting_keys());
        let imported = json.and_then(|json| settings_model::import(&json, keys).map_err(|err| err.to_string()));
        report(match imported {
            Ok(0) => "That file has no Equicord settings.".to_owned(),
            Ok(count) => format!("Imported {count} settings."),
            Err(err) => format!("Import failed: {err}."),
        });
    });
}

fn export_settings() {
    std::thread::spawn(|| {
        let Some(path) = pick(true) else { return };
        let keys = TOGGLES
            .iter()
            .map(|t| (t.key.to_owned(), Literal::Bool(t.default)))
            .chain(plugins::setting_keys());
        let text = serde_json::to_string_pretty(&settings_model::export(keys)).unwrap_or_default();
        report(match std::fs::write(&path, text) {
            Ok(()) => format!("Exported to {}.", path.display()),
            Err(err) => format!("Export failed: {err}"),
        });
    });
}

pub fn render(g: &Gpui) -> Div {
    let status = STATUS.lock().ok().and_then(|status| *status);
    let page = g.child(
        g.stack(16.0),
        g.text_block(
            &SharedString::new("Backup & Restore"),
            &SharedString::new(status.unwrap_or("Import and export your Equicord settings as a JSON file.")),
        ),
    );
    let page = g.child(
        page,
        g.action_row(
            false,
            None,
            &[
                ("Import Settings", "", 0.0, import_settings),
                ("Export Settings", "", 0.0, export_settings),
            ],
        ),
    );
    g.center(page)
}
