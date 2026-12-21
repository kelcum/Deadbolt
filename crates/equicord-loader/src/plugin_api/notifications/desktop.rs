use core::ffi::c_void;
use core::mem::transmute;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(windows)]
use serde_json::json;

#[cfg(windows)]
use super::card::CLICK_EVENT;
use super::card::Click;
use crate::api::SharedString;
use crate::components::gpui;
use crate::log;
use crate::utils::flow::{self, Value};
#[cfg(windows)]
use crate::utils::hook::Hook;
use crate::utils::image::{Branch, Image, Survivors};

// os_notifications::Notification, moved into show. A Windows PathBuf ends in a flag the Unix one lacks, which moves
// everything after the second path up a word.
const PATH: usize = if cfg!(windows) { 0x20 } else { 0x18 };
const SHIFT: usize = 0x20 - PATH;
const NOTIFICATION: usize = 0x1b8 - SHIFT;
const ICON: usize = 0x40;
const TAG: usize = 0x90 - SHIFT;
const TITLE: usize = 0xa8 - SHIFT;
const BODY: usize = 0xc0 - SHIFT;

static SHOW: AtomicUsize = AtomicUsize::new(0);
static SESSION: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static QUEUE: Mutex<Vec<Desktop>> = Mutex::new(Vec::new());
static CLICKS: Mutex<Vec<(u64, Click)>> = Mutex::new(Vec::new());

struct Desktop {
    id: u64,
    title: String,
    body: String,
    icon: Option<PathBuf>,
}

// Box<dyn FnOnce(bool, &mut App)> of a zero-sized closure.
#[repr(C)]
struct Vtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: *const c_void,
}

// SAFETY: the vtable contains only immutable function pointers and layout data.
unsafe impl Sync for Vtable {}

static POSTED: Vtable = Vtable {
    drop: 0,
    size: 0,
    align: 1,
    call_once: posted as *const c_void,
};

extern "C-unwind" fn posted(_closure: usize, _shown: bool, _app: *mut c_void) {}

// Windows os_notifications::show: &Session, the Notification it moves, the posted callback and &mut App.
#[cfg(windows)]
type Show = extern "C-unwind" fn(*const u8, *mut u8, usize, *const Vtable, *mut c_void);
// The show Linux and macOS post with: &Session, the Notification it moves, no reply target, the options, the posted
// callback and &mut App.
#[cfg(not(windows))]
type Show = extern "C-unwind" fn(*const u8, *mut u8, usize, usize, *const [u8; 2], usize, *const Vtable, *mut c_void);
// The toast click handler: the launch argument as a &str, then the typed reply.
#[cfg(windows)]
type ToastClick = extern "C-unwind" fn(*const u8, usize, *mut c_void);

#[cfg(windows)]
extern "C-unwind" fn toast_clicked(launch: *const u8, len: usize, reply: *mut c_void) {
    // SAFETY: Phoenix passes the launch argument as a valid &str.
    let text = unsafe { core::slice::from_raw_parts(launch, len) };
    let id = core::str::from_utf8(text)
        .ok()
        .and_then(|text| text.split('|').next()?.strip_prefix("equicord-")?.parse::<u64>().ok());
    let click = id.and_then(|id| {
        let clicks = CLICKS.lock().unwrap_or_else(|err| err.into_inner());
        clicks.iter().find(|&&(known, _)| known == id).copied()
    });
    match click {
        Some((id, Click::Plugin)) => crate::bridge::dispatch_event(CLICK_EVENT, json!({ "id": id })),
        Some((_, Click::Log)) => crate::components::settings::tabs::equicord::open_notification_log(),
        Some((_, Click::Restart)) => crate::patches::relaunch::request(),
        None => {}
    }
    // SAFETY: set before the entry is patched.
    let original: ToastClick = unsafe { transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(launch, len, reply);
}

// A SmolStr has the layout of a SharedString, and Phoenix frees the one it moves in with the notification. `None`
// when Phoenix's allocator has no memory for a long text.
fn smol(text: &str) -> Option<[u8; 24]> {
    let text = SharedString::try_owned(text)?;
    // SAFETY: SharedString is three words with no Drop, so its bytes carry the one owner it holds.
    Some(unsafe { core::mem::transmute::<SharedString, [u8; 24]>(text) })
}

// What Phoenix's own restricted hours warning passes: no header, actions, reply or deep link.
fn notification(desktop: &Desktop) -> Option<[u8; NOTIFICATION]> {
    let mut out = [0; NOTIFICATION];
    for vec in [0x10, 0x28] {
        out[vec + 8] = 8;
    }
    for none in [ICON, 0x60 - SHIFT, 0x78 - SHIFT] {
        out[none..none + 8].fill(0xff);
    }
    for none in [0xd8, 0xf0, 0x108, 0x120, 0x138, 0x150, 0x198] {
        out[none - SHIFT] = 0xff;
    }
    out[TAG..TAG + 24].copy_from_slice(&smol(&format!("equicord-{}", desktop.id))?);
    out[TITLE..TITLE + 24].copy_from_slice(&smol(&desktop.title)?);
    out[BODY..BODY + 24].copy_from_slice(&smol(&desktop.body)?);
    Some(out)
}

fn show_queued(app: *mut c_void) {
    let queued = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|err| err.into_inner()));
    // SAFETY: the session lookup takes the app and returns an Option<&Session>.
    let session: extern "C-unwind" fn(*mut c_void) -> *const u8 = unsafe { transmute(SESSION.load(Ordering::Relaxed)) };
    let session = session(app);
    if session.is_null() {
        return log("notifications: nobody is signed in, a desktop notification was dropped");
    }
    // SAFETY: located as os_notifications::show, whose arguments Show spells out.
    let show: Show = unsafe { transmute(SHOW.load(Ordering::Relaxed)) };
    for desktop in queued {
        let Some(mut notification) = notification(&desktop) else {
            log(&format!(
                "notifications: Phoenix's allocator had no memory for the text of desktop notification {}, it was dropped",
                desktop.id
            ));
            continue;
        };
        if let Some(icon) = &desktop.icon {
            let path = icon.to_string_lossy();
            let bytes = gpui::allocate(1, path.len());
            if !bytes.is_null() {
                // SAFETY: `bytes` holds `path.len()` bytes from Phoenix's allocator, which frees
                // the PathBuf it moves.
                unsafe { core::ptr::copy_nonoverlapping(path.as_ptr(), bytes, path.len()) };
                notification[ICON..ICON + 8].copy_from_slice(&path.len().to_le_bytes());
                notification[ICON + 8..ICON + 16].copy_from_slice(&(bytes as usize).to_le_bytes());
                notification[ICON + 16..ICON + 24].copy_from_slice(&path.len().to_le_bytes());
                if cfg!(windows) {
                    notification[ICON + 24] = 1;
                }
            }
        }
        #[cfg(windows)]
        show(session, notification.as_mut_ptr(), 1, &POSTED, app);
        #[cfg(not(windows))]
        show(session, notification.as_mut_ptr(), 0, 0, &[0, 1], 1, &POSTED, app);
    }
}

pub fn available() -> bool {
    SHOW.load(Ordering::Relaxed) != 0
}

pub fn show(id: u64, title: &str, body: &str, icon: Option<String>, click: Click) {
    {
        let mut clicks = CLICKS.lock().unwrap_or_else(|err| err.into_inner());
        if clicks.len() >= 128 {
            clicks.remove(0);
        }
        clicks.push((id, click));
    }
    let title: String = title.chars().take(200).collect();
    let body: String = body.chars().take(2000).collect();
    std::thread::spawn(move || {
        let icon = icon.and_then(|url| {
            let bytes = crate::api::rest::download_https(&url)?;
            let path = crate::home()
                .join("cache")
                .join(format!("notification-{}.png", id % 32));
            std::fs::create_dir_all(path.parent()?).ok()?;
            std::fs::write(&path, bytes).ok()?;
            Some(path)
        });
        QUEUE
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(Desktop { id, title, body, icon });
        if let Err(refusal) = super::on_app(show_queued) {
            log(&format!(
                "notifications: a desktop notification was dropped: {refusal:?}"
            ));
        }
        super::wake();
    });
}

// Friend request alert -> os_notifications::show -> post, which logs at column 42 of os_notifications/mod.rs. Linux
// calls post itself with the options.
fn locate_show(image: &Image) -> Result<usize, String> {
    let alerts: Vec<usize> = image
        .find(b"friend request alert")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_bounds(site))
        .flat_map(|(start, end)| image.calls_in(start, end))
        .map(|(_, target)| target)
        .collect();
    image
        .choose_in_file(&[b"os_notifications/mod.rs"], 42, Survivors::Agree, |(post, _)| {
            if alerts.contains(&post) {
                return Ok(post);
            }
            let posters: Vec<usize> = image
                .call_refs(post)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .collect();
            let mut shows: Vec<usize> = alerts
                .iter()
                .copied()
                .filter(|target| posters.contains(target))
                .collect();
            shows.sort_unstable();
            shows.dedup();
            match shows[..] {
                [show] => Ok(show),
                _ => Err(format!("{} shows", shows.len())),
            }
        })
        .named("notification show")
}

// The tag before the first | of a toast's launch argument comes back to this handler on a click.
fn locate_click(image: &Image) -> Result<usize, String> {
    let mut handlers: Vec<usize> = image
        .find(b"toast click routed")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    handlers.sort_unstable();
    handlers.dedup();
    match handlers[..] {
        [handler] => Ok(handler),
        _ => Err(format!("toast click handler not unique ({} matches)", handlers.len())),
    }
}

// The voice session lookup falls back to any signed-in account with a warning that names "voice".
fn locate_session(image: &Image) -> Result<usize, String> {
    let mut lookups = Vec::new();
    for fallback in image
        .find(b"call isn't bound to an account window; using a signed-in account")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
    {
        let mut sites = image.call_refs(fallback);
        sites.extend(image.through_slots(fallback, Branch::CallOrJump));
        for site in sites {
            let Some((start, end)) = image.function_bounds(site) else {
                continue;
            };
            let asker = flow::walk(image, start, end, |insn, state| {
                if insn.at == site {
                    ControlFlow::Break(state.argument(0))
                } else {
                    ControlFlow::Continue(())
                }
            });
            if let Some(Value::Address(text)) = asker
                && image.read(text, 5) == Some(b"voice")
            {
                lookups.push(start);
            }
        }
    }
    lookups.sort_unstable();
    lookups.dedup();
    match lookups[..] {
        [lookup] => Ok(lookup),
        _ => Err(format!("session lookup not unique ({} matches)", lookups.len())),
    }
}

pub fn install(image: &Image) -> String {
    if cfg!(windows) && image.arm64 {
        return "no desktop notifications on arm64".to_owned();
    }
    let found = locate_show(image).and_then(|show| Ok((show, locate_session(image)?)));
    let (show, session) = match found {
        Ok(found) => found,
        Err(err) => return format!("desktop notifications: {err}"),
    };
    #[cfg(windows)]
    let clicks = {
        let click = match locate_click(image) {
            Ok(click) => click,
            Err(err) => return format!("desktop notifications: {err}"),
        };
        // SAFETY: click starts the toast click handler, whose ABI ToastClick matches.
        if let Err(err) = unsafe { Hook::install(click, toast_clicked as *const () as usize, &TRAMPOLINE) } {
            return format!("desktop notifications: click hook failed: {err}");
        }
        format!(", clicks at {click:#x}")
    };
    #[cfg(not(windows))]
    let clicks = "";
    SESSION.store(session, Ordering::Relaxed);
    SHOW.store(show, Ordering::Relaxed);
    format!("desktop notifications at {show:#x}{clicks}")
}

#[cfg(test)]
mod tests {
    use super::{Desktop, notification, smol};
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn short_text_goes_inline_after_its_length() {
        let inline = smol("nobody").unwrap();
        assert_eq!(&inline[..7], b"\x06nobody");
    }

    #[test]
    fn a_long_text_without_memory_from_phoenix_refuses_the_notification() {
        let long = "nobody sent a message long enough to need its own allocation";
        assert_eq!(smol(long), None);
        let desktop = Desktop {
            id: 1,
            title: "nobody".to_owned(),
            body: long.to_owned(),
            icon: None,
        };
        assert!(notification(&desktop).is_none());
    }

    #[test]
    fn locates_the_desktop_notification() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "desktop_notifications");
            pins.address("show", super::locate_show(&image).unwrap());
            pins.address("session", super::locate_session(&image).unwrap());
            if variable == "EQUICORD_TEST_PE" {
                pins.address("click", super::locate_click(&image).unwrap());
            }
        }
    }
}
