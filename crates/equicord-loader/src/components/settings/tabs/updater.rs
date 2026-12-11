#[cfg(windows)]
use std::ffi::c_void;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::plugins::intern;
use crate::api::{notifications, rest, settings_model};
use crate::components::gpui::{Div, Gpui, SharedString};
use crate::log;
use crate::patches::relaunch;

const REPO: &str = "Equicord/Equicord-2";
const REPO_URL: &str = "https://github.com/Equicord/Equicord-2";
const HASH: &str = env!("EQUICORD_GIT_HASH");
const SOURCE: &str = env!("EQUICORD_SOURCE_DIR");
#[cfg(windows)]
const ASSET: &str = "equicord.dll";
#[cfg(target_os = "macos")]
const ASSET: &str = "libequicord.dylib";
#[cfg(target_os = "linux")]
const ASSET: &str = "libequicord.so";
#[cfg(windows)]
const MAGIC: &[u8] = b"MZ";
#[cfg(target_os = "linux")]
const MAGIC: &[u8] = b"\x7fELF";
const SURFACE: [f32; 4] = [0.65, 0.08, 0.52, 0.05];
const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const LINK: [f32; 4] = [0.6, 0.85, 0.62, 1.0];
const RED: [f32; 4] = [0.0, 0.8, 0.65, 1.0];

// Mana button variants and size.
const PRIMARY: u8 = 0;
const SECONDARY: u8 = 1;
const SMALL: u8 = 1;

#[derive(Clone, Copy)]
struct Commit {
    short: &'static str,
    url: &'static str,
    by: &'static str,
    message: &'static str,
}

type Commits = Vec<Commit>;

#[derive(Clone)]
enum State {
    Idle,
    Checking,
    UpToDate,
    Newer(Commits),
    // The download URL and size of a release asset. None in dev builds, which rebuild instead.
    Outdated(&'static str, Commits, Option<(String, usize)>),
    Updating(&'static str),
    Updated,
    Failed(&'static str),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
static AUTO: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut *mut c_void) -> i32;
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[repr(C)]
struct DlInfo {
    file: *const core::ffi::c_char,
    base: *mut core::ffi::c_void,
    symbol: *const core::ffi::c_char,
    address: *mut core::ffi::c_void,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[link(name = "dl")]
extern "C" {
    fn dladdr(address: *const core::ffi::c_void, info: *mut DlInfo) -> i32;
}

fn set(state: State) {
    let notify = match state {
        State::Updated | State::Failed(_) => AUTO.swap(false, Ordering::Relaxed) && matches!(state, State::Updated),
        _ => false,
    };
    *STATE.lock().unwrap_or_else(|err| err.into_inner()) = state;
    if notify && settings_model::get("autoUpdateNotification") {
        notifications::show("Equicord has been updated!");
    }
}

#[cfg(windows)]
pub(crate) fn module() -> Result<PathBuf, &'static str> {
    use std::os::windows::ffi::OsStringExt;
    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    let mut handle = std::ptr::null_mut();
    let mut name = [0u16; 1024];
    // SAFETY: the address is in this module, and the name buffer outlives the call.
    let len = unsafe {
        match GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, module as *const c_void, &mut handle) {
            0 => 0,
            _ => GetModuleFileNameW(handle, name.as_mut_ptr(), name.len() as u32) as usize,
        }
    };
    match len {
        1..1024 => Ok(PathBuf::from(OsString::from_wide(&name[..len]))),
        _ => Err("Could not find the loaded equicord.dll."),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn module() -> Result<PathBuf, &'static str> {
    use std::os::unix::ffi::OsStringExt;
    let mut info = DlInfo {
        file: std::ptr::null(),
        base: std::ptr::null_mut(),
        symbol: std::ptr::null(),
        address: std::ptr::null_mut(),
    };
    // SAFETY: the address is in this library, and its name stays valid while the library is loaded.
    let file = unsafe {
        match dladdr(module as *const core::ffi::c_void, &mut info) {
            0 => None,
            _ if info.file.is_null() => None,
            _ => Some(core::ffi::CStr::from_ptr(info.file).to_bytes().to_vec()),
        }
    };
    file.map(|file| PathBuf::from(OsString::from_vec(file)))
        .filter(|path| path.is_absolute())
        .ok_or(if cfg!(target_os = "macos") {
            "Could not find the loaded libequicord.dylib."
        } else {
            "Could not find the loaded libequicord.so."
        })
}

fn aside(path: &Path) -> std::io::Result<PathBuf> {
    let mut moved = path.as_os_str().to_owned();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    moved.push(format!(".old-{stamp}"));
    fs::rename(path, &moved).map(|()| PathBuf::from(moved))
}

// A loaded module can be renamed but not overwritten.
fn replace(live: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut staged = live.as_os_str().to_owned();
    staged.push(".new");
    fs::write(&staged, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
    }
    let moved = aside(live).ok();
    fs::rename(&staged, live).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
        if let Some(moved) = &moved {
            let _ = fs::rename(moved, live);
        }
    })
}

fn run(dir: &Path, argv: &[&str]) -> Result<String, &'static str> {
    let name = argv
        .iter()
        .filter(|arg| !matches!(**arg, "cmd" | "/C"))
        .take(2)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let mut command = Command::new(argv[0]);
    command
        .args(&argv[1..])
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("LD_PRELOAD")
        .env_remove("DYLD_INSERT_LIBRARIES")
        .stdin(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let output = command
        .output()
        .map_err(|err| intern(format!("Could not run {name}: {err}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    log(&format!("updater: {name} failed\n{stderr}{stdout}"));
    let reason = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("no output");
    Err(intern(format!("{name} failed: {reason}")))
}

fn failure(result: Result<rest::Response, String>) -> State {
    State::Failed(match result {
        Ok(response) => intern(format!("GitHub returned status {}.", response.status)),
        Err(err) => {
            log(&format!("updater: {err}"));
            intern(format!("Could not reach GitHub: {err}"))
        }
    })
}

fn outdated(commits: Commits, download: Option<(String, usize)>) -> State {
    let text = match commits.len() {
        1 => "There is 1 update available.".to_owned(),
        count => format!("There are {count} updates available."),
    };
    State::Outdated(intern(text), commits, download)
}

fn finish(state: State) {
    let outdated = matches!(state, State::Outdated(..));
    set(state);
    if !outdated || !AUTO.load(Ordering::Relaxed) {
        AUTO.store(false, Ordering::Relaxed);
    } else if settings_model::get("autoUpdate") && !cfg!(feature = "dev") {
        update();
    } else {
        AUTO.store(false, Ordering::Relaxed);
        notifications::show("A new version of Equicord is available!");
    }
}

// An installed update waits for its restart, a check then would compare the
// build that still runs and offer the same update again.
fn may_check(state: &State) -> bool {
    match state {
        State::Checking | State::Updating(_) | State::Updated => false,
        State::Idle | State::UpToDate | State::Newer(_) | State::Outdated(..) | State::Failed(_) => true,
    }
}

fn check() {
    let mut state = STATE.lock().unwrap_or_else(|err| err.into_inner());
    if !may_check(&state) {
        return;
    }
    *state = State::Checking;
    drop(state);
    if cfg!(feature = "dev") {
        std::thread::spawn(|| {
            let root = Path::new(SOURCE);
            let commits = |range: &str| {
                run(root, &["git", "log", range, "--pretty=format:%H%x00%an%x00%s"]).map(|out| {
                    out.lines()
                        .filter_map(|line| {
                            let mut fields = line.splitn(3, '\0');
                            let (sha, author, message) = (fields.next()?, fields.next()?, fields.next()?);
                            let short = sha.get(..7).unwrap_or(sha);
                            Some(Commit {
                                short: intern(short.to_owned()),
                                url: intern(format!("https://github.com/{REPO}/commit/{sha}")),
                                by: intern(format!("by {author}")),
                                message: intern(message.to_owned()),
                            })
                        })
                        .collect::<Commits>()
                })
            };
            let found = run(root, &["git", "fetch"]).and_then(|_| Ok((commits("@{u}..HEAD")?, commits("HEAD..@{u}")?)));
            finish(match found {
                Ok((newer, _)) if !newer.is_empty() => State::Newer(newer),
                Ok((_, behind)) if behind.is_empty() => State::UpToDate,
                Ok((_, behind)) => outdated(behind, None),
                Err(err) => State::Failed(err),
            });
        });
        return;
    }
    if HASH.is_empty() {
        return finish(State::Failed("This build has no commit hash."));
    }
    let request = serde_json::json!({
        "method": "GET",
        "path": format!("https://api.github.com/repos/{REPO}/releases/latest"),
        "headers": {
            "Accept": "application/vnd.github+json",
            "User-Agent": "Equicord/2.0",
        },
    });
    rest::external(&request, |result| {
        let release: Value = match result {
            Ok(response) if response.status == 200 => match serde_json::from_str(&response.text) {
                Ok(val) => val,
                Err(_) => return finish(State::Failed("GitHub returned unreadable release data.")),
            },
            Ok(response) if response.status == 404 => return finish(State::Failed("No release found on GitHub.")),
            other => return finish(failure(other)),
        };
        let Some(tag) = release["tag_name"].as_str().filter(|s| !s.is_empty()) else {
            return finish(State::Failed("GitHub release is missing a tag name."));
        };
        let download = release["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|asset| asset["name"] == ASSET)
            .and_then(|asset| {
                Some((
                    asset["browser_download_url"].as_str()?.to_owned(),
                    asset["size"].as_u64()? as usize,
                ))
            });
        let request = serde_json::json!({
            "method": "GET",
            "path": format!("https://api.github.com/repos/{REPO}/compare/{HASH}...{tag}"),
            "headers": {
                "Accept": "application/vnd.github+json",
                "User-Agent": "Equicord/2.0",
            },
        });
        rest::external(&request, move |result| {
            finish(match result {
                Ok(response) if response.status == 200 => match serde_json::from_str::<Value>(&response.text) {
                    Ok(json) => {
                        let commits = json["commits"].as_array().into_iter().flatten().rev().map(|commit| {
                            let message = commit["commit"]["message"].as_str().unwrap_or_default();
                            let sha = commit["sha"].as_str().unwrap_or_default();
                            let author = commit["author"]["login"]
                                .as_str()
                                .or(commit["commit"]["author"]["name"].as_str())
                                .unwrap_or("Unknown");
                            Commit {
                                short: intern(sha.get(..7).unwrap_or(sha).to_owned()),
                                url: intern(format!("https://github.com/{REPO}/commit/{sha}")),
                                by: intern(format!("by {author}")),
                                message: intern(message.lines().next().unwrap_or_default().to_owned()),
                            }
                        });
                        let list: Vec<Commit> = commits.collect();
                        match (json["ahead_by"].as_u64(), download) {
                            (Some(0), _) => State::UpToDate,
                            (None, _) => State::Failed("GitHub returned incomplete comparison data."),
                            (_, None) => State::Failed(intern(format!("The latest release has no {ASSET}."))),
                            (_, download) => outdated(list, download),
                        }
                    }
                    Err(_) => State::Failed("GitHub returned unreadable comparison data."),
                },
                Ok(response) if response.status == 404 => State::Failed("This build's commit is not on GitHub."),
                other => failure(other),
            });
        });
    });
}

fn is_valid_binary(bytes: &[u8]) -> bool {
    #[cfg(target_os = "macos")]
    {
        bytes.starts_with(b"\xcf\xfa\xed\xfe")
            || bytes.starts_with(b"\xca\xfe\xba\xbe")
            || bytes.starts_with(b"\xbe\xba\xfe\xca")
    }
    #[cfg(not(target_os = "macos"))]
    {
        bytes.starts_with(MAGIC)
    }
}

fn download_update(url: String, size: usize, redirects_left: u8) {
    let request = serde_json::json!({
        "method": "GET",
        "path": url,
        "headers": { "Accept": "application/octet-stream" },
    });
    rest::external(&request, move |result| match result {
        Ok(response) if (300..400).contains(&response.status) => {
            let loc = response
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                .map(|(_, v)| v.clone());
            match loc {
                Some(next) if redirects_left > 0 && next.starts_with("https://") => {
                    download_update(next, size, redirects_left - 1);
                }
                _ => set(State::Failed("Could not download the update (redirect).")),
            }
        }
        Ok(response) if response.status == 200 && response.bytes.len() == size && is_valid_binary(&response.bytes) => {
            std::thread::spawn(move || {
                let installed = module().and_then(|live| {
                    replace(&live, &response.bytes)
                        .map_err(|err| intern(format!("Could not install the update: {err}")))
                });
                set(match installed {
                    Ok(()) => State::Updated,
                    Err(err) => State::Failed(err),
                });
            });
        }
        Ok(response) if response.status == 200 => {
            set(State::Failed(intern(format!("The download is not a valid {ASSET}."))))
        }
        other => set(failure(other)),
    });
}

fn update() {
    let mut state = STATE.lock().unwrap_or_else(|err| err.into_inner());
    let State::Outdated(_, _, download) = &*state else {
        return;
    };
    let download = download.clone();
    *state = State::Updating("Updating...");
    drop(state);
    let Some((url, size)) = download else {
        std::thread::spawn(rebuild);
        return;
    };
    download_update(url, size, 4);
}

fn rebuild() {
    let root = Path::new(SOURCE);
    let plugins = root.join("plugins");
    let output = root.join("target").join("release").join(ASSET);
    let live = match module() {
        Ok(live) => live,
        Err(err) => return set(State::Failed(err)),
    };
    // Loaded straight from the build output. Windows locks it, and cargo hard-links it to deps.
    let moved: Vec<(PathBuf, PathBuf)> = match fs::canonicalize(&live).ok() == fs::canonicalize(&output).ok() {
        true => [
            output.clone(),
            root.join("target").join("release").join("deps").join(ASSET),
        ]
        .into_iter()
        .filter_map(|path| Some((aside(&path).ok()?, path)))
        .collect(),
        false => Vec::new(),
    };
    let pnpm: &[&str] = if cfg!(windows) {
        &["cmd", "/C", "pnpm"]
    } else {
        &["pnpm"]
    };
    let steps = [
        ("Pulling...", root, vec!["git", "pull"]),
        (
            "Installing dependencies...",
            plugins.as_path(),
            [pnpm, &["install"]].concat(),
        ),
        (
            "Bundling plugins...",
            plugins.as_path(),
            [pnpm, &["run", "bundle"]].concat(),
        ),
        (
            "Building...",
            root,
            vec![
                "cargo",
                "build",
                "--release",
                "-p",
                "equicord-loader",
                "--features",
                "dev",
            ],
        ),
    ];
    let built = steps.iter().try_for_each(|(status, dir, argv)| {
        set(State::Updating(status));
        run(dir, argv).map(drop)
    });
    let installed = built.and_then(|()| match moved.is_empty() {
        true => fs::read(&output)
            .and_then(|bytes| replace(&live, &bytes))
            .map_err(|err| intern(format!("Could not install the build: {err}"))),
        false => Ok(()),
    });
    if installed.is_err() {
        for (moved, path) in &moved {
            if !path.exists() {
                let _ = fs::rename(moved, path);
            }
        }
    }
    set(match installed {
        Ok(()) => State::Updated,
        Err(err) => State::Failed(err),
    });
}

pub fn start() {
    if let Ok(live) = module() {
        let prefix = format!("{}.old-", live.file_name().unwrap_or_default().to_string_lossy());
        for entry in live
            .parent()
            .and_then(|dir| fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
        {
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    if cfg!(feature = "dev") && !settings_model::get("autoUpdate") {
        return;
    }
    AUTO.store(true, Ordering::Relaxed);
    if cfg!(feature = "dev") {
        return check();
    }
    // Phoenix's HTTP client is not ready this early.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        check();
    });
}

pub fn render(g: &Gpui) -> Div {
    if matches!(*STATE.lock().unwrap_or_else(|err| err.into_inner()), State::Idle) {
        check();
    }
    let page = g.child(
        g.stack(16.0),
        g.text_block(
            &SharedString::new("Update Preferences"),
            &SharedString::new("Control how Equicord keeps itself up to date. You can choose to update automatically in the background or be notified when new updates are available."),
        ),
    );
    let page = g.child(
        page,
        g.switch_row(
            "autoUpdate",
            "Automatically update",
            if cfg!(feature = "dev") {
                "When enabled, Equicord checks for new commits when Discord starts. Dev builds are never rebuilt automatically."
            } else {
                "When enabled, Equicord will automatically download and install updates in the background without asking for confirmation. You'll need to restart Discord to apply the changes."
            },
            settings_model::get("autoUpdate"),
            settings_model::set,
        ),
    );
    let page = g.child(
        page,
        g.switch_with(
            "autoUpdateNotification",
            "Get notified when an automatic update completes",
            "Receive a notification when Equicord finishes downloading an update in the background, so you know when to restart Discord.",
            settings_model::get("autoUpdateNotification"),
            !settings_model::get("autoUpdate"),
            settings_model::set,
        ),
    );
    static COMMIT: OnceLock<[&'static str; 2]> = OnceLock::new();
    let [hash, commit] = *COMMIT.get_or_init(|| {
        if HASH.is_empty() {
            [
                format!("(v{})", env!("CARGO_PKG_VERSION")),
                format!("commit\x1f{REPO_URL}"),
            ]
            .map(intern)
        } else {
            [
                format!("({})", HASH.get(..7).unwrap_or(HASH)),
                format!("https://github.com/{REPO}/commit/{HASH}"),
            ]
            .map(intern)
        }
    });
    let source = match cfg!(feature = "dev") {
        true => (SOURCE, None),
        false => (REPO, Some(REPO_URL)),
    };
    let page = g.child(page, g.divider());
    let page = g.child(
        page,
        g.text_block(
            &SharedString::new("Repository"),
            &SharedString::new(if cfg!(feature = "dev") {
                "This is the source checkout Equicord rebuilds from."
            } else {
                "This is the GitHub repository where Equicord fetches updates from."
            }),
        ),
    );
    let open_url = |arg: &'static str| {
        let url = arg.split_once('\x1f').map_or(arg, |(_, url)| url);
        super::equicord::open(OsStr::new(url));
    };
    let page = g.child(page, g.rich_text(&[source, (hash, Some(commit))], 14.0, LINK, open_url));
    let page = g.child(page, g.divider());
    let state = STATE.lock().unwrap_or_else(|err| err.into_inner()).clone();
    let status = match &state {
        State::Idle | State::Checking => "Checking for updates...",
        State::UpToDate => "You're running the latest version of Equicord.",
        State::Newer(_) => "Your local copy has more recent commits than the remote repository. This usually happens when you've made local changes. Please stash or reset them before updating.",
        State::Outdated(text, ..) => text,
        State::Updating(status) => status,
        State::Updated => "Successfully updated. Restart now to apply the changes?",
        State::Failed(_) => "Could not complete the update check.",
    };
    let page = g.child(
        page,
        g.text_block(&SharedString::new("Updates"), &SharedString::new(status)),
    );
    let page = if let State::Failed(message) = &state {
        let notice = g.rich_text(&[(message, None)], 14.0, RED, open_url);
        g.child(page, g.notice("icons/Warning.svg", RED, notice))
    } else {
        page
    };
    let row = g.style(g.flex(g.div()), |style| style.px::<2>(style.layout.gap, 8.0));
    let page = match &state {
        State::Idle | State::Checking => g.child(
            page,
            g.button_with(row, "Checking...", PRIMARY, SMALL, false, None, true, check),
        ),
        State::Updating(label) => {
            let row = g.button_with(row, "Check for Updates", SECONDARY, SMALL, false, None, true, check);
            g.child(
                page,
                g.button_with(row, label, PRIMARY, SMALL, false, None, true, update),
            )
        }
        State::Updated => g.child(
            page,
            g.button_with(row, "Restart", PRIMARY, SMALL, false, None, false, relaunch::request),
        ),
        State::Outdated(..) => {
            let row = g.button_with(row, "Check for Updates", SECONDARY, SMALL, false, None, false, check);
            g.child(
                page,
                g.button_with(row, "Update Now", PRIMARY, SMALL, false, None, false, update),
            )
        }
        _ => g.child(
            page,
            g.button_with(row, "Check for Updates", PRIMARY, SMALL, false, None, false, check),
        ),
    };
    let page = match &state {
        State::Newer(commits) | State::Outdated(_, commits, _) => {
            let list = commits.iter().fold(g.stack(8.0), |list, entry| {
                let target = intern(format!("commit\x1f{}", entry.url));
                let header = g.rich_text(
                    &[(entry.short, Some(target)), (entry.by, None)],
                    12.0,
                    LINK,
                    open_url,
                );
                let card = g.child(g.card(4.0, 12.0, SURFACE, true), header);
                g.child(list, g.child(card, g.text(entry.message, 14.0, 0.0, TEXT)))
            });
            g.child(page, list)
        }
        _ => page,
    };
    g.center(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    #[cfg(windows)]
    #[test]
    fn a_loaded_dll_is_replaced_and_its_leftover_kept_aside() {
        use std::os::windows::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("eq-updater-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let live = dir.join("version.dll");
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        fs::copy(system.join("version.dll"), &live).unwrap();
        let name: Vec<u16> = live.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a copy of a system DLL with no side effects on load, freed below.
        let handle = unsafe { LoadLibraryW(name.as_ptr()) };
        assert!(!handle.is_null());
        assert!(fs::write(&live, b"MZ new").is_err());

        replace(&live, b"MZ new").unwrap();
        assert_eq!(fs::read(&live).unwrap(), b"MZ new");
        let left: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != "version.dll")
            .collect();
        assert_eq!(left.len(), 1);
        assert!(left[0].starts_with("version.dll.old-"));

        replace(&live, b"MZ newer").unwrap();
        assert_eq!(fs::read(&live).unwrap(), b"MZ newer");
        // SAFETY: the handle came from LoadLibraryW above.
        unsafe { FreeLibrary(handle) };
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_check_runs_while_one_is_under_way_or_an_update_waits_for_its_restart() {
        for state in [State::Checking, State::Updating("Downloading"), State::Updated] {
            assert!(!may_check(&state));
        }
        for state in [
            State::Idle,
            State::UpToDate,
            State::Newer(Vec::new()),
            State::Outdated("1 update available", Vec::new(), None),
            State::Failed("made-up failure"),
        ] {
            assert!(may_check(&state));
        }
    }

    #[test]
    fn a_failed_command_reports_its_last_line() {
        let dir = std::env::temp_dir().join(format!("eq-updater-run-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let err = run(&dir, &["git", "rev-parse", "--is-inside-work-tree"]).unwrap_err();
        assert!(
            err.starts_with("git rev-parse failed: fatal: not a git repository"),
            "{err}"
        );
        assert!(run(&dir, &["git", "--version"]).unwrap().starts_with("git version"));
        assert!(run(&dir, &["equicord-no-such-program"]).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_loaded_module_is_found() {
        let live = module().unwrap();
        assert!(live.is_absolute() && live.is_file(), "{}", live.display());
    }
}
