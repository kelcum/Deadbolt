use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};

use crate::api::settings_model;
use crate::log;
use crate::plugin_api::notifications::{self, AppRefusal, card};

const CORE: [&str; 6] = [
    "SafeMode",
    "DeadboltDoctor",
    "CrashHandler",
    "EquicordToolbox",
    "NoTrack",
    "Settings",
];
const FAILED_STARTS: u64 = 2;
const SETTLED: Duration = Duration::from_secs(35);
const ANNOUNCED: Duration = Duration::from_secs(3);

static ACTIVE: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<()> = Mutex::new(());
static RUNNING: OnceLock<File> = OnceLock::new();

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

pub fn is_core(name: &str) -> bool {
    CORE.contains(&name)
}

pub fn holds(name: &str) -> bool {
    active() && !is_core(name)
}

pub fn plugin_of(key: &str) -> Option<&str> {
    key.strip_prefix("plugins.")?
        .strip_suffix(".enabled")
        .filter(|name| !name.contains('.'))
}

fn file(extension: &str) -> PathBuf {
    let exe = std::env::current_exe().ok();
    let name = exe
        .as_ref()
        .and_then(|exe| exe.file_stem())
        .map_or_else(|| "Discord".into(), |name| name.to_string_lossy());
    crate::home()
        .join("settings")
        .join(format!("safe-mode-{name}.{extension}"))
}

fn read() -> Value {
    fs::read(file("json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn change(edit: impl FnOnce(&mut Value)) -> Result<Value, String> {
    let _held = STATE.lock().unwrap_or_else(|err| err.into_inner());
    let mut state = read();
    edit(&mut state);
    let path = file("json");
    let temporary = file("json.tmp");
    fs::create_dir_all(path.with_file_name(""))
        .and_then(|()| fs::write(&temporary, state.to_string()))
        .and_then(|()| fs::rename(&temporary, &path))
        .map_err(|err| format!("safe mode: the state could not be saved: {err}"))?;
    Ok(state)
}

fn enabled() -> BTreeSet<String> {
    settings_model::saved_plugins()
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(name, _)| name)
        .collect()
}

fn suspect(state: &Value) -> Option<String> {
    let good: BTreeSet<String> = state["lastGood"]
        .as_array()?
        .iter()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect();
    let mut added = enabled()
        .into_iter()
        .filter(|name| !good.contains(name) && !is_core(name));
    added.next().filter(|_| added.next().is_none())
}

fn first_running() -> bool {
    let path = file("lock");
    let _ = fs::create_dir_all(path.with_file_name(""));
    let Ok(lock) = File::create(path) else { return true };
    lock.try_lock().is_ok() && RUNNING.set(lock).is_ok()
}

fn failed_starts(discord: &[u8]) -> Option<u64> {
    let state: Value = serde_json::from_slice(discord).ok()?;
    match state["stable"].as_bool()? {
        true => Some(0),
        false => state["attempts"].as_u64(),
    }
}

fn discord_state() -> Option<Vec<u8>> {
    let exe = std::env::current_exe().ok()?;
    fs::read(exe.parent()?.parent()?.join("phoenix/boot-state")).ok()
}

fn begin(count: bool, discord: Option<u64>) {
    let changed = change(|state| {
        let failed = discord.unwrap_or_else(|| state["failedStarts"].as_u64().unwrap_or(0));
        if count && state["active"] != true && failed >= FAILED_STARTS {
            state["suspect"] = json!(suspect(state));
            state["active"] = json!(true);
        }
        if count {
            state["failedStarts"] = json!(failed + 1);
        }
    });
    let state = changed.unwrap_or_else(|err| {
        std::thread::spawn(move || log(&err));
        read()
    });
    if state["active"] == true {
        ACTIVE.store(true, Ordering::Relaxed);
        settings_model::hold_plugins();
    }
}

pub fn boot() {
    begin(first_running(), discord_state().and_then(|state| failed_starts(&state)));
    if active() {
        std::thread::spawn(|| {
            once_app_answers(ANNOUNCED, || {
                log("safe mode: only the core plugins are running");
                announce();
            })
        });
    }
    std::thread::spawn(|| once_app_answers(SETTLED, started_well));
}

fn once_app_answers(wait: Duration, then: fn()) {
    static ANSWERED: AtomicBool = AtomicBool::new(false);
    std::thread::sleep(wait);
    while !ANSWERED.load(Ordering::Relaxed) {
        match notifications::on_app(|_| ANSWERED.store(true, Ordering::Relaxed)) {
            Err(AppRefusal::NotHooked) => break,
            _ => notifications::wake(),
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    then();
}

fn started_well() {
    let good = enabled();
    if let Err(err) = change(|state| {
        state["failedStarts"] = json!(0);
        if state["active"] != true {
            state["lastGood"] = json!(good);
        }
    }) {
        log(&err);
    }
}

fn announce() -> Option<u64> {
    let state = read();
    let body = match (state["manual"] == true, state["suspect"].as_str()) {
        (true, _) => "Only the core plugins are running.".to_owned(),
        (_, suspect) => format!(
            "Discord didn't start properly twice in a row, so Deadbolt only loaded its core plugins. {}",
            match suspect {
                Some(name) => format!("{name} looks like the cause."),
                None => "It couldn't tell which plugin caused it.".to_owned(),
            }
        ),
    };
    notifications::show_clicking(
        &json!({
            "title": "Deadbolt is in safe mode",
            "body": format!("{body} Click here to turn everything back on."),
            "color": "var(--status-danger)",
            "permanent": true,
            "noPersist": true,
        }),
        card::Click::LeaveSafeMode,
    )
}

const NO_SETTINGS_TITLE: &str = "Deadbolt needs an update";
const NO_SETTINGS: &str = "Discord changed something, so Deadbolt can't show its settings page right now. Your plugins and settings are still there. The page comes back with the next Deadbolt update.";

pub fn announce_no_settings() {
    #[cfg(windows)]
    std::thread::spawn(|| {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBoxW(owner: *mut std::ffi::c_void, text: *const u16, title: *const u16, style: u32) -> i32;
        }
        const MB_ICONINFORMATION: u32 = 0x40;
        const MB_SETFOREGROUND: u32 = 0x1_0000;
        std::thread::sleep(ANNOUNCED);
        let [text, title] =
            [NO_SETTINGS, NO_SETTINGS_TITLE].map(|text| format!("{text}\0").encode_utf16().collect::<Vec<_>>());
        // SAFETY: both texts are null-terminated and outlive the call, which returns once the box is closed.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_ICONINFORMATION | MB_SETFOREGROUND,
            )
        };
    });
    #[cfg(not(windows))]
    std::thread::spawn(|| {
        once_app_answers(ANNOUNCED, || {
            notifications::show_rich(&json!({
                "title": NO_SETTINGS_TITLE,
                "body": NO_SETTINGS,
                "color": "var(--status-danger)",
                "permanent": true,
            }));
        })
    });
}

fn enter() -> Result<(), String> {
    change(|state| {
        state["active"] = json!(true);
        state["manual"] = json!(true);
        state["suspect"] = Value::Null;
        state["failedStarts"] = json!(0);
    })
    .map(drop)
}

pub fn leave() -> Result<(), String> {
    change(|state| {
        state["active"] = json!(false);
        state["manual"] = json!(false);
        state["suspect"] = Value::Null;
        state["failedStarts"] = json!(0);
    })
    .map(drop)
}

pub fn restarting() {
    if let Err(err) = change(|state| state["failedStarts"] = json!(0)) {
        log(&err);
    }
}

pub fn leave_and_restart() {
    match leave() {
        Ok(()) => crate::patches::relaunch::request(),
        Err(err) => {
            log(&err);
            notifications::show("Deadbolt could not leave safe mode.");
        }
    }
}

pub fn register() {
    super::natives::register("safeMode", |_| {
        let plugins: Vec<String> = match active() {
            true => super::all()
                .into_iter()
                .filter(|plugin| !plugin.required && plugin.enabled_by_default)
                .map(|plugin| (plugin.name.to_owned(), true))
                .chain(settings_model::saved_plugins())
                .collect::<std::collections::BTreeMap<_, _>>()
                .into_iter()
                .filter(|(name, on)| *on && !is_core(name))
                .map(|(name, _)| name)
                .collect(),
            false => Vec::new(),
        };
        Ok(json!({ "active": active(), "suspect": read()["suspect"], "plugins": plugins }))
    });
    super::natives::register("enterSafeMode", |_| enter().map(|()| Value::Null));
    super::natives::register("leaveSafeMode", |args| {
        if let Some(name) = args[0].as_str().filter(|name| !name.is_empty() && holds(name)) {
            settings_model::keep_off(name)?;
        }
        leave().map(|()| Value::Null)
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::api::settings_model::tests::Home;

    pub(crate) struct Active;

    impl Active {
        pub(crate) fn new() -> Active {
            ACTIVE.store(true, Ordering::Relaxed);
            settings_model::hold_plugins();
            Active
        }
    }

    impl Drop for Active {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::Relaxed);
            settings_model::tests::release_held();
        }
    }

    const FLAG: &str = "plugins.SafeTestOn.enabled";

    fn disk() -> Value {
        serde_json::from_slice(&fs::read(crate::home().join("settings/settings.json")).unwrap()).unwrap()
    }

    #[test]
    fn two_failed_starts_hold_the_plugins_and_a_good_one_resets_the_count() {
        let _home = Home::new("safe-mode-count");
        settings_model::remove("plugins.CrashHandler.enabled");
        settings_model::put(FLAG, json!(true));
        begin(true, None);
        started_well();
        assert_eq!(read()["failedStarts"], 0);
        settings_model::put("plugins.SafeTestNew.enabled", json!(true));
        let before = disk();
        begin(true, None);
        begin(false, None);
        begin(true, None);
        assert!(!active());
        begin(true, None);
        let _active = Active;
        assert!(active());
        assert_eq!(read()["suspect"], "SafeTestNew");
        assert!(!crate::plugins::is_enabled("SafeTestOn", false, false));
        assert!(!crate::plugins::is_enabled("SafeTestDefault", false, true));
        assert!(crate::plugins::is_enabled("CrashHandler", false, true));
        assert!(crate::plugins::is_enabled("SafeTestRequired", true, false));
        started_well();
        assert_eq!(read()["active"], true);
        assert_eq!(disk(), before);
        leave().unwrap();
        assert_eq!((&read()["active"], &read()["failedStarts"]), (&json!(false), &json!(0)));
        settings_model::remove(FLAG);
        settings_model::remove("plugins.SafeTestNew.enabled");
    }

    #[test]
    fn discords_own_count_decides_when_it_has_one() {
        let failed = |state: &str| failed_starts(state.as_bytes());
        assert_eq!(failed(r#"{"attempts":2,"stable":false}"#), Some(2));
        assert_eq!(failed(r#"{"attempts":2,"stable":true}"#), Some(0));
        assert_eq!(failed(r#"{"attempts":0,"stable":false,"fell_back_after":3}"#), Some(0));
        assert_eq!(failed(""), None);
        let _home = Home::new("safe-mode-discord");
        begin(true, None);
        begin(true, None);
        begin(true, Some(1));
        begin(false, Some(2));
        assert!(!active());
        begin(true, Some(2));
        let _active = Active;
        assert!(active());
    }

    #[test]
    fn a_restart_from_deadbolt_is_no_failed_start() {
        let _home = Home::new("safe-mode-restart");
        begin(true, None);
        begin(true, None);
        restarting();
        begin(true, None);
        assert!(!active());
        assert_eq!(read()["failedStarts"], 1);
    }

    #[test]
    fn several_new_plugins_name_no_suspect() {
        let _home = Home::new("safe-mode-suspect");
        started_well();
        for name in ["SafeTestA", "SafeTestB"] {
            settings_model::put(&format!("plugins.{name}.enabled"), json!(true));
        }
        assert_eq!(suspect(&read()), None);
        settings_model::remove("plugins.SafeTestB.enabled");
        assert_eq!(suspect(&read()).as_deref(), Some("SafeTestA"));
        settings_model::remove("plugins.SafeTestA.enabled");
    }

    #[test]
    fn held_plugins_stay_on_in_saves_exports_and_imports() {
        let _home = Home::new("safe-mode-held");
        settings_model::put(FLAG, json!(true));
        settings_model::put("plugins.SafeTestTwo.enabled", json!(true));
        let _active = Active::new();
        assert!(!settings_model::get(FLAG));

        settings_model::put("plugins.SafeTestOn.note", json!("x"));
        assert_eq!(disk()[FLAG], true);
        fs::remove_file(crate::home().join("settings/settings.json")).unwrap();
        settings_model::put("plugins.SafeTestOn.note", json!("y"));
        assert_eq!(disk()[FLAG], true);

        let keys = || crate::plugin_api::settings::plugin_keys(None);
        let backup = settings_model::export(keys());
        assert_eq!(backup["settings"]["plugins"]["SafeTestOn"]["enabled"], true);
        let other = json!({ "plugins": { "SafeTestOn": { "enabled": false }, "SafeTestThree": { "enabled": true } } });
        settings_model::import(&other, crate::plugin_api::settings::plugin_keys(Some(&other))).unwrap();
        assert_eq!(
            (&disk()[FLAG], &disk()["plugins.SafeTestThree.enabled"]),
            (&json!(false), &json!(true))
        );
        assert!(!settings_model::get("plugins.SafeTestThree.enabled"));

        settings_model::keep_off("SafeTestTwo").unwrap();
        assert_eq!(disk()["plugins.SafeTestTwo.enabled"], false);
        settings_model::set("plugins.SafeTestThree.enabled", true);
        assert!(settings_model::get("plugins.SafeTestThree.enabled"));
        for name in ["On", "Two", "Three"] {
            settings_model::remove(&format!("plugins.SafeTest{name}.enabled"));
        }
        settings_model::remove("plugins.SafeTestOn.note");
    }

    #[test]
    fn a_manual_start_does_not_blame_a_failed_start() {
        let _home = Home::new("safe-mode-manual");
        enter().unwrap();
        begin(true, None);
        let _active = Active;
        assert!(active());
        assert_eq!(read()["manual"], true);
        assert!(announce().is_some());
    }
}
