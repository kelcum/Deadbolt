// Mana toasts need &mut App, so show() queues the text for the next App::push_effect.
#![cfg_attr(not(windows), allow(dead_code))]

use core::ffi::c_void;
use core::mem::transmute;
use core::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::Value;

use crate::components::gpui::SharedString;
use crate::log;
use crate::plugins::natives;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static TOAST: AtomicUsize = AtomicUsize::new(0);
static DEFER: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static TASKS: Mutex<Vec<fn(*mut c_void)>> = Mutex::new(Vec::new());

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

type PushEffect = extern "C-unwind" fn(*mut c_void, *mut c_void);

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
    let original: PushEffect = unsafe { transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(app, effect);
}

extern "C-unwind" fn show_queued(_closure: *mut u8, app: *mut c_void) {
    let texts = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|err| err.into_inner()));
    // SAFETY: the helper takes a target (tag 0 is every window), the app, a
    // SharedString it moves and the toast kind.
    let toast: extern "C-unwind" fn(*const [usize; 3], *mut c_void, *const SharedString, u8) =
        unsafe { transmute(TOAST.load(Ordering::Relaxed)) };
    for text in texts {
        toast(&[0; 3], app, &SharedString::new(text), 0);
    }
    let tasks = std::mem::take(&mut *TASKS.lock().unwrap_or_else(|err| err.into_inner()));
    for task in tasks {
        task(app);
    }
}

// Main thread tasks waiting at once, past which on_app refuses.
const MOST_TASKS: usize = 32;

#[derive(Debug, PartialEq)]
pub enum AppRefusal {
    NotHooked,
    Full,
}

// Runs task on the main thread with &mut App when effects next flush.
pub fn on_app(task: fn(*mut c_void)) -> Result<(), AppRefusal> {
    if TRAMPOLINE.load(Ordering::Acquire) == 0 {
        return Err(AppRefusal::NotHooked);
    }
    queue_task(&mut TASKS.lock().unwrap_or_else(|err| err.into_inner()), task)?;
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
    if TRAMPOLINE.load(Ordering::Acquire) == 0 {
        return log(&format!("notification: {text}"));
    }
    QUEUE.lock().unwrap_or_else(|err| err.into_inner()).push(text);
    PENDING.store(true, Ordering::Release);
}

// Boot warning -> toast helper -> push -> boxed closure -> App::defer -> App::push_effect.
fn locate(image: &Image) -> Result<[usize; 3], String> {
    let calls = |at: usize| -> Vec<usize> {
        let (start, end) = image.function_bounds(at).unwrap_or((at, at));
        image
            .calls_in(at, end)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| !(start..end).contains(target))
            .collect()
    };
    let sites: Vec<usize> = image
        .find(b"DESKTOP_SECRETS_SESSION_ONLY_WARNING")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("boot warning not unique ({} matches)", sites.len()));
    };
    let [_, toast, ..] = calls(site)[..] else {
        return Err("toast helper not found".to_owned());
    };
    let [_, push] = calls(toast)[..] else {
        return Err("toast push not found".to_owned());
    };
    let [_, boxed] = calls(push)[..] else {
        return Err("toast defer not found".to_owned());
    };
    let [_, defer] = calls(boxed)[..] else {
        return Err("App::defer not found".to_owned());
    };
    let [push_effect, ..] = calls(defer)[..] else {
        return Err("App::push_effect not found".to_owned());
    };
    Ok([toast, defer, push_effect])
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
    match unsafe { Hook::install(push_effect, detour as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => {
            natives::register("showToast", |args| {
                let text = args[0].as_str().ok_or("expected a string")?;
                show(Box::leak(text.to_owned().into_boxed_str()));
                Ok(Value::Null)
            });
            format!("notifications: hooked at {push_effect:#x}")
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
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = super::locate(&image).unwrap();
        Pins::open(&image, "notifications").addresses("toast_path", found);
    }
}
