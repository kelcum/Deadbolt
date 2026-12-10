// Mana toasts need &mut App, so show() queues the text for the next App::push_effect.
#![cfg_attr(not(windows), allow(dead_code))]

use core::ffi::c_void;
use core::mem::transmute;
use core::ptr::NonNull;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use iced_x86::Code;
use serde_json::{json, Value};

use crate::api::gateway;
use crate::components::gpui::SharedString;
use crate::log;
use crate::plugins::natives;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Format, Image};
use crate::utils::sync::lock;

static TOAST: AtomicUsize = AtomicUsize::new(0);
static DEFER: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: Trampoline<PushEffect> = Trampoline::new();
static CLICK_TRAMPOLINE: Trampoline<ToastClick> = Trampoline::new();
static PENDING: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static TASKS: Mutex<Vec<fn(*mut c_void)>> = Mutex::new(Vec::new());
static DESKTOP: AtomicUsize = AtomicUsize::new(0);
static DESKTOP_QUEUE: Mutex<Vec<Desktop>> = Mutex::new(Vec::new());
static NEXT_DESKTOP: AtomicU32 = AtomicU32::new(1);

pub const CLICK_EVENT: &str = "equicord:notificationClick";
const TITLE_LIMIT: usize = 200;
const BODY_LIMIT: usize = 2000;
// os_notifications::Notification, moved into show.
const NOTIFICATION: usize = 0x1b8;
const ICON: usize = 0x40;
const TAG: usize = 0x90;
const TITLE: usize = 0xa8;
const BODY: usize = 0xc0;

struct Desktop {
    id: u32,
    title: String,
    body: String,
    icon: Option<PathBuf>,
}

// Box<dyn FnOnce(&mut App)> of a zero-sized closure.
#[repr(C)]
struct Vtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: *const c_void,
}

// SAFETY: the vtable contains only immutable function pointers and layout data.
unsafe impl Sync for Vtable {}

static SHOW: Vtable = Vtable {
    drop: 0,
    size: 0,
    align: 1,
    call_once: show_queued as *const c_void,
};

// Box<dyn FnOnce(bool, &mut App)> Phoenix calls once the notification is posted, with true when
// the system showed it.
static POSTED: Vtable = Vtable {
    drop: 0,
    size: 0,
    align: 1,
    call_once: posted as *const c_void,
};

type PushEffect = extern "C-unwind" fn(*mut c_void, *mut c_void);
// os_notifications::show: &Session, the Notification it moves, the posted callback's data and
// vtable, &mut App.
type ShowDesktop = extern "C-unwind" fn(*const u8, *mut u8, usize, *const Vtable, *mut c_void);
// The toast click handler: the launch argument as a &str, then the typed reply.
type ToastClick = extern "C-unwind" fn(*const u8, usize, *mut c_void);

extern "C-unwind" fn posted(_id: usize, _shown: bool, _app: *mut c_void) {}

extern "C-unwind" fn toast_clicked(launch: *const u8, len: usize, reply: *mut c_void) {
    // SAFETY: Phoenix passes the launch argument as a valid &str.
    let launch = unsafe { core::slice::from_raw_parts(launch, len) };
    let id = core::str::from_utf8(launch)
        .ok()
        .and_then(|launch| launch.split('|').next()?.strip_prefix("equicord-")?.parse::<u32>().ok());
    if let Some(id) = id {
        gateway::emit(CLICK_EVENT, &json!({ "id": id }).to_string());
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { CLICK_TRAMPOLINE.original() };
    original(launch.as_ptr(), len, reply);
}

extern "C-unwind" fn detour(app: *mut c_void, effect: *mut c_void) {
    if PENDING.load(Ordering::Relaxed) && PENDING.swap(false, Ordering::Acquire) {
        // SAFETY: App::defer takes the app and a boxed FnOnce(&mut App), which runs
        // when effects flush, after any leased window is back.
        unsafe {
            let defer: extern "C-unwind" fn(*mut c_void, *mut u8, *const Vtable) =
                transmute(DEFER.load(Ordering::Relaxed));
            defer(app, NonNull::dangling().as_ptr(), &SHOW);
        }
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    original(app, effect);
}

extern "C-unwind" fn show_queued(_closure: *mut u8, app: *mut c_void) {
    let texts = std::mem::take(&mut *lock(&QUEUE));
    // SAFETY: the helper takes a target (tag 0 is every window), the app, a
    // SharedString it moves and the toast kind.
    let toast: extern "C-unwind" fn(*const [usize; 3], *mut c_void, *const SharedString, u8) =
        unsafe { transmute(TOAST.load(Ordering::Relaxed)) };
    for text in texts {
        toast(&[0; 3], app, &SharedString::new(text), 0);
    }
    let tasks = std::mem::take(&mut *lock(&TASKS));
    for task in tasks {
        task(app);
    }
}

// SmolStr: up to 23 bytes inline after their length, or 0x18 and a &'static str.
fn smol(text: &str) -> [u8; 24] {
    let mut out = [0; 24];
    if text.len() < 24 {
        out[0] = text.len() as u8;
        out[1..=text.len()].copy_from_slice(text.as_bytes());
    } else {
        let text = crate::components::gpui::intern(text.to_owned());
        out[0] = 0x18;
        out[8..16].copy_from_slice(&(text.as_ptr() as usize).to_le_bytes());
        out[16..].copy_from_slice(&text.len().to_le_bytes());
    }
    out
}

// What Phoenix's own restricted hours warning passes: no header, actions, reply, deep link or icon.
fn notification(desktop: &Desktop) -> [u8; NOTIFICATION] {
    let mut out = [0; NOTIFICATION];
    for vec in [0x10, 0x28] {
        out[vec + 8] = 8;
    }
    for none in [ICON, 0x60, 0x78] {
        out[none..none + 8].fill(0xff);
    }
    for none in [0xd8, 0xf0, 0x108, 0x120, 0x138, 0x150, 0x198] {
        out[none] = 0xff;
    }
    out[TAG..TAG + 24].copy_from_slice(&smol(&format!("equicord-{}", desktop.id)));
    out[TITLE..TITLE + 24].copy_from_slice(&smol(&desktop.title));
    out[BODY..BODY + 24].copy_from_slice(&smol(&desktop.body));
    out
}

fn show_desktop_queued(app: *mut c_void) {
    let queued = std::mem::take(&mut *lock(&DESKTOP_QUEUE));
    #[cfg(windows)]
    let session = crate::api::actions::session(app);
    #[cfg(not(windows))]
    let session = core::ptr::null::<u8>();
    if session.is_null() {
        return log("notifications: nobody is signed in, a desktop notification was dropped");
    }
    // SAFETY: located as os_notifications::show, whose arguments ShowDesktop spells out.
    let show: ShowDesktop = unsafe { transmute(DESKTOP.load(Ordering::Relaxed)) };
    for desktop in queued {
        let mut notification = notification(&desktop);
        if let (Some(icon), Some(allocate)) = (&desktop.icon, crate::components::gpui::allocator()) {
            let path = icon.to_string_lossy();
            // SAFETY: Phoenix's allocator takes an alignment and a size, and Phoenix frees the
            // PathBuf it moves with the same allocator.
            unsafe {
                let allocate: extern "C" fn(usize, usize) -> *mut u8 = transmute(allocate);
                let bytes = allocate(1, path.len());
                if !bytes.is_null() {
                    core::ptr::copy_nonoverlapping(path.as_ptr(), bytes, path.len());
                    notification[ICON..ICON + 8].copy_from_slice(&path.len().to_le_bytes());
                    notification[ICON + 8..ICON + 16].copy_from_slice(&(bytes as usize).to_le_bytes());
                    notification[ICON + 16..ICON + 24].copy_from_slice(&path.len().to_le_bytes());
                    notification[ICON + 24] = 1;
                }
            }
        }
        show(session, notification.as_mut_ptr(), desktop.id as usize, &POSTED, app);
    }
}

// Queues a desktop notification and returns its id, which CLICK_EVENT carries when it is clicked.
pub fn show_desktop(title: &str, body: &str, icon: Option<String>) -> Result<u32, String> {
    if DESKTOP.load(Ordering::Relaxed) == 0 {
        return Err("desktop notifications are not available on this build".to_owned());
    }
    let title = title.trim();
    if title.is_empty() || title.chars().count() > TITLE_LIMIT || title.chars().any(char::is_control) {
        return Err(format!(
            "a notification title needs 1 to {TITLE_LIMIT} characters and no control characters"
        ));
    }
    if body.chars().count() > BODY_LIMIT || body.chars().any(|c| c.is_control() && c != '\n') {
        return Err(format!(
            "a notification body takes at most {BODY_LIMIT} characters and no control characters but line breaks"
        ));
    }
    let id = NEXT_DESKTOP.fetch_add(1, Ordering::Relaxed);
    let desktop = Desktop {
        id,
        title: title.to_owned(),
        body: body.to_owned(),
        icon: None,
    };
    let Some(url) = icon else {
        queue_desktop(desktop);
        return Ok(id);
    };
    if !url.starts_with("https://") {
        return Err("a notification icon has to be an https URL".to_owned());
    }
    let request = json!({ "method": "GET", "path": url, "headers": {} });
    crate::api::rest::external(&request, move |response| {
        let mut desktop = desktop;
        match response {
            Ok(response) if (200..300).contains(&response.status) => {
                let path = crate::home()
                    .join("cache")
                    .join(format!("notification-{}.png", desktop.id % 32));
                match crate::utils::files::replace(&path, response.bytes) {
                    Ok(()) => desktop.icon = Some(path),
                    Err(err) => log(&format!("notifications: the icon could not be saved: {err}")),
                }
            }
            Ok(response) => log(&format!(
                "notifications: the icon request failed with status {}",
                response.status
            )),
            Err(err) => log(&format!("notifications: the icon request failed: {err}")),
        }
        queue_desktop(desktop);
    });
    Ok(id)
}

fn queue_desktop(desktop: Desktop) {
    lock(&DESKTOP_QUEUE).push(desktop);
    if let Err(refusal) = on_app(show_desktop_queued) {
        log(&format!(
            "notifications: a desktop notification was dropped: {refusal:?}"
        ));
    }
}

// Main thread tasks waiting at once, past which on_app refuses.
const MOST_TASKS: usize = 32;

#[derive(Debug, PartialEq)]
pub enum AppRefusal {
    NotHooked,
    Full,
}

pub fn on_app_ready() -> bool {
    TRAMPOLINE.has_trampoline()
}

// Runs task on the main thread with &mut App when effects next flush.
pub fn on_app(task: fn(*mut c_void)) -> Result<(), AppRefusal> {
    if !TRAMPOLINE.has_trampoline() {
        return Err(AppRefusal::NotHooked);
    }
    queue_task(&mut lock(&TASKS), task)?;
    PENDING.store(true, Ordering::Release);
    Ok(())
}

fn queue_task(tasks: &mut Vec<fn(*mut c_void)>, task: fn(*mut c_void)) -> Result<(), AppRefusal> {
    if tasks.len() >= MOST_TASKS {
        return Err(AppRefusal::Full);
    }
    tasks.push(task);
    Ok(())
}

pub fn show(text: &'static str) {
    if !TRAMPOLINE.has_trampoline() {
        return log(&format!("notification: {text}"));
    }
    lock(&QUEUE).push(text);
    PENDING.store(true, Ordering::Release);
}

// The functions called from site to the end of its function. ELF builds also call through GOT slots.
fn callees_after(image: &Image, site: usize) -> Vec<usize> {
    let (start, end) = image.function_bounds(site).unwrap_or((site, site));
    let slots = matches!(image.format, Format::Elf);
    image
        .instructions(site, end - site)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|ins| match ins.code() {
            Code::Call_rel32_64 | Code::Jmp_rel32_64 => Some(ins.near_branch_target() as usize),
            Code::Call_rm64 | Code::Jmp_rm64 if slots && ins.is_ip_rel_memory_operand() => {
                image.read_usize(ins.ip_rel_memory_address() as usize)
            }
            _ => None,
        })
        .filter(|target| !(start..end).contains(target))
        .collect()
}

// Boot warning -> toast helper -> push -> boxed closure -> App::defer -> App::push_effect.
fn locate(image: &Image) -> Result<[usize; 3], String> {
    let sites: Vec<usize> = image.string_refs(b"DESKTOP_SECRETS_SESSION_ONLY_WARNING");
    let [site] = sites[..] else {
        return Err(format!("boot warning not unique ({} matches)", sites.len()));
    };
    let [_, toast, ..] = callees_after(image, site)[..] else {
        return Err("toast helper not found".to_owned());
    };
    let [_, push] = callees_after(image, toast)[..] else {
        return Err("toast push not found".to_owned());
    };
    let [_, boxed, ..] = callees_after(image, push)[..] else {
        return Err("toast defer not found".to_owned());
    };
    let [_, defer, ..] = callees_after(image, boxed)[..] else {
        return Err("App::defer not found".to_owned());
    };
    let [push_effect, ..] = callees_after(image, defer)[..] else {
        return Err("App::push_effect not found".to_owned());
    };
    Ok([toast, defer, push_effect])
}

// Friend request alert -> os_notifications::show -> post, which logs at column 42 of
// os_notifications/mod.rs.
fn locate_desktop(image: &Image) -> Result<usize, String> {
    let posts = image.functions_at_column(b"os_notifications/mod.rs", 42);
    let [(post, _)] = posts[..] else {
        return Err(format!("notification post not unique ({} matches)", posts.len()));
    };
    let posters: Vec<usize> = image
        .call_refs(post)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let shows: Vec<usize> = image
        .string_refs(b"friend request alert")
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .flat_map(|(start, end)| image.calls_in(start, end))
        .map(|(_, target)| target)
        .filter(|target| posters.contains(target))
        .collect();
    unique(shows, "notification show")
}

// The tag before the first | of a toast's launch argument comes back to this handler on a click.
fn locate_click(image: &Image) -> Result<usize, String> {
    let handlers = image
        .string_refs(b"toast click routed")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    unique(handlers, "toast click handler")
}

pub fn install(image: &Image) -> String {
    let [toast, defer, push_effect] = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("notifications: {err}"),
    };
    TOAST.store(toast, Ordering::Relaxed);
    DEFER.store(defer, Ordering::Relaxed);
    // SAFETY: the target starts App::push_effect(&mut App, Effect), and the detour
    // matches its ABI.
    match unsafe { Hook::install(push_effect, &TRAMPOLINE, detour) } {
        Ok(_) => {
            natives::register("showToast", |args| {
                let text = args[0].as_str().ok_or("expected a string")?;
                show(crate::components::gpui::intern(text.to_owned()));
                Ok(Value::Null)
            });
            let desktop = match (locate_desktop(image), locate_click(image)) {
                (Ok(show), Ok(click)) => {
                    // SAFETY: click starts the toast click handler, whose ABI ToastClick matches.
                    match unsafe { Hook::install(click, &CLICK_TRAMPOLINE, toast_clicked) } {
                        Ok(_) => {
                            DESKTOP.store(show, Ordering::Relaxed);
                            format!("desktop notifications at {show:#x}, clicks at {click:#x}")
                        }
                        Err(err) => format!("desktop notifications: click hook failed: {err}"),
                    }
                }
                (Err(err), _) | (_, Err(err)) => format!("desktop notifications: {err}"),
            };
            format!("notifications: hooked at {push_effect:#x}, {desktop}")
        }
        Err(err) => format!("notifications: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    fn nothing(_app: *mut core::ffi::c_void) {}

    #[test]
    fn a_full_queue_refuses_the_next_task_and_keeps_the_rest() {
        let mut tasks = Vec::new();
        for _ in 0..32 {
            assert_eq!(super::queue_task(&mut tasks, nothing), Ok(()));
        }
        assert_eq!(super::queue_task(&mut tasks, nothing), Err(super::AppRefusal::Full));
        assert_eq!(tasks.len(), 32);
    }

    #[test]
    fn locates_the_toast_path() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "notifications").addresses("toast_path", found);
        }
    }

    #[test]
    fn locates_the_desktop_notification() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let mut pins = Pins::open(&image, "desktop_notifications");
        pins.address("show", super::locate_desktop(&image).unwrap());
        pins.address("click", super::locate_click(&image).unwrap());
    }
}
