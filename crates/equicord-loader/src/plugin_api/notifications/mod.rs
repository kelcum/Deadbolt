// Mana toasts need &mut App, so show() queues the text for the next App::push_effect.
#![cfg_attr(not(windows), allow(dead_code))]

pub mod card;
pub mod desktop;

use core::ffi::c_void;
use core::mem::transmute;
use core::ptr::NonNull;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use iced_x86::{Code, Decoder, DecoderOptions};
use serde_json::{Value, json};

use crate::api::{SharedString, datastore, settings_model};
use crate::components::gpui::intern;
use crate::log;
use crate::plugins::natives;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

type AppTask = Box<dyn FnOnce(*mut c_void) + Send>;

static TOAST: AtomicUsize = AtomicUsize::new(0);
static DEFER: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicBool = AtomicBool::new(false);
pub static CARDS: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<Vec<(&'static str, u8)>> = Mutex::new(Vec::new());
static APP_TASKS: Mutex<Vec<AppTask>> = Mutex::new(Vec::new());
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
    // SAFETY: set before the entry is patched.
    let original: PushEffect = unsafe { transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    if PENDING.load(Ordering::Relaxed) && PENDING.swap(false, Ordering::Acquire) {
        #[cfg(target_arch = "aarch64")]
        {
            // On macOS arm64, App::defer is inlined as Effect::Defer (tag 4, 64-byte Effect) -> App::push_effect.
            let mut deferred: [usize; 8] = [
                4,
                NonNull::<u8>::dangling().as_ptr() as usize,
                &SHOW as *const Vtable as usize,
                0,
                0,
                0,
                0,
                0,
            ];
            original(app, deferred.as_mut_ptr().cast());
        }
        #[cfg(not(target_arch = "aarch64"))]
        // SAFETY: App::defer takes the app and a boxed FnOnce(&mut App), which runs
        // when effects flush, after any leased window is back.
        unsafe {
            let defer: extern "C-unwind" fn(*mut c_void, *mut u8, *const Vtable) =
                transmute(DEFER.load(Ordering::Relaxed));
            defer(app, NonNull::dangling().as_ptr(), &SHOW);
        }
    }
    original(app, effect);
}

extern "C-unwind" fn show_queued(_closure: *mut u8, app: *mut c_void) {
    let items = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|err| err.into_inner()));
    let tasks = std::mem::take(&mut *APP_TASKS.lock().unwrap_or_else(|err| err.into_inner()));
    let fn_tasks = std::mem::take(&mut *TASKS.lock().unwrap_or_else(|err| err.into_inner()));
    let toast_fn = TOAST.load(Ordering::Relaxed);
    if toast_fn != 0 && !items.is_empty() {
        // SAFETY: the helper takes a target (tag 0 is every window), the app, a
        // SharedString it moves and the toast kind.
        let toast: extern "C-unwind" fn(*const [usize; 3], *mut c_void, *const SharedString, u8) =
            unsafe { transmute(toast_fn) };
        for (text, kind) in items {
            toast(&[0; 3], app, &SharedString::new(text), kind);
        }
    }
    for task in tasks {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task(app)));
    }
    for task in fn_tasks {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task(app)));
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

pub fn run_on_app(task: impl FnOnce(*mut c_void) + Send + 'static) -> bool {
    if TRAMPOLINE.load(Ordering::Acquire) == 0 {
        return false;
    }
    APP_TASKS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push(Box::new(task));
    PENDING.store(true, Ordering::Release);
    true
}

const LOG_KEY: &str = "notification-log";
const DEFAULT_LOG_LIMIT: usize = 50;
static NEXT_LOG_ID: AtomicU64 = AtomicU64::new(1);

fn log_limit() -> usize {
    settings_model::value("notifications.logLimit")
        .and_then(|v| v.as_u64())
        .map_or(DEFAULT_LOG_LIMIT, |n| n as usize)
}

fn persist_entry(title: &str, body: &str, icon: Option<&str>, image: Option<&str>, color: Option<&str>) {
    let limit = log_limit();
    if limit == 0 {
        return;
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let seq = NEXT_LOG_ID.fetch_add(1, Ordering::Relaxed);
    let id = format!("{timestamp}-{seq}");
    let mut entries = datastore::get(None, LOG_KEY)
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let mut entry = json!({
        "id": id,
        "title": title,
        "body": body,
        "timestamp": timestamp,
    });
    if let Some(icon) = icon.filter(|s| !s.is_empty()) {
        entry["icon"] = Value::from(icon);
    }
    if let Some(image) = image.filter(|s| !s.is_empty()) {
        entry["image"] = Value::from(image);
    }
    if let Some(color) = color.filter(|s| !s.is_empty()) {
        entry["color"] = Value::from(color);
    }
    entries.insert(0, entry);
    // Original Equicord treats logLimit == 200 as unlimited.
    if limit != 200 && entries.len() > limit {
        entries.truncate(limit);
    }
    let _ = datastore::set(None, LOG_KEY.to_owned(), Value::Array(entries));
}

pub fn parse_kind(value: &Value) -> u8 {
    if let Some(n) = value.as_u64() {
        return (n as u8).min(3);
    }
    match value.as_str().map(str::to_ascii_lowercase).as_deref() {
        Some("success" | "positive") => 1,
        Some("warning" | "warn") => 2,
        Some("critical" | "danger" | "error") => 3,
        _ => 0,
    }
}

pub(crate) fn intern_toast(mut text: String) -> &'static str {
    const MAX_TOAST_BYTES: usize = 512;
    const MAX_INTERNED: usize = 256;
    static INTERNED: Mutex<Option<std::collections::HashSet<&'static str>>> = Mutex::new(None);
    if text.len() > MAX_TOAST_BYTES {
        let mut end = MAX_TOAST_BYTES;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    let mut guard = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(std::collections::HashSet::new);
    if let Some(&existing) = set.get(text.as_str()) {
        return existing;
    }
    if set.len() >= MAX_INTERNED {
        return "Equicord notification";
    }
    let leaked: &'static str = Box::leak(text.into_boxed_str());
    set.insert(leaked);
    leaked
}

pub fn show_with_kind(text: &'static str, kind: u8) {
    if TRAMPOLINE.load(Ordering::Acquire) == 0 {
        return log(&format!("notification[{kind}]: {text}"));
    }
    QUEUE
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push((text, kind.min(3)));
    PENDING.store(true, Ordering::Release);
}

pub fn show(text: &'static str) {
    show_with_kind(text, 0);
}

pub fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn aspect(bytes: &[u8]) -> Option<f32> {
    let big = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let short = |at: usize| Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let little = |at: usize, len: usize| {
        let bytes = bytes.get(at..at + len)?;
        Some(bytes.iter().rev().fold(0u32, |n, &byte| n << 8 | u32::from(byte)))
    };
    let (width, height) = match bytes {
        [0x89, b'P', b'N', b'G', ..] => (big(16)?, big(20)?),
        [b'G', b'I', b'F', ..] => (little(6, 2)?, little(8, 2)?),
        [b'R', b'I', b'F', b'F', ..] if bytes.get(12..16) == Some(b"VP8X") => (little(24, 3)? + 1, little(27, 3)? + 1),
        [0xff, 0xd8, ..] => {
            let mut at = 2;
            loop {
                let marker = short(at)?;
                // Start of frame, which C4, C8 and CC are not.
                if matches!(marker, 0xffc0..=0xffcf) && !matches!(marker, 0xffc4 | 0xffc8 | 0xffcc) {
                    break (short(at + 7)?.into(), short(at + 5)?.into());
                }
                at += 2 + usize::from(short(at + 2)?);
            }
        }
        _ => return None,
    };
    (width > 0 && height > 0).then(|| height as f32 / width as f32)
}

// Blocks on the download, so only off the main thread.
pub fn image_asset(url: &str) -> Option<(&'static str, f32)> {
    static ASSETS: Mutex<Option<HashMap<String, (&'static str, f32)>>> = Mutex::new(None);
    const MOST: usize = 256;
    let cached = ASSETS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .get_or_insert_default()
        .get(url)
        .copied();
    if cached.is_some() {
        return cached;
    }
    let bytes = crate::api::rest::download_https(url)?;
    let extension = match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, ..] => "jpg",
        [b'G', b'I', b'F', ..] => "gif",
        [b'R', b'I', b'F', b'F', ..] => "webp",
        _ => return None,
    };
    let mut assets = ASSETS.lock().unwrap_or_else(|err| err.into_inner());
    let assets = assets.get_or_insert_default();
    if assets.len() >= MOST {
        return None;
    }
    let path = intern(format!("equicord/notification/{}.{extension}", assets.len()));
    let asset = (path, aspect(&bytes).unwrap_or(9.0 / 16.0));
    crate::components::artwork::add(path, Vec::leak(bytes));
    assets.insert(url.to_owned(), asset);
    Some(asset)
}

pub fn loaded_image(url: &str) -> Option<&'static str> {
    static REQUESTED: Mutex<Option<HashMap<String, Option<&'static str>>>> = Mutex::new(None);
    let mut requested = REQUESTED.lock().unwrap_or_else(|err| err.into_inner());
    let requested = requested.get_or_insert_default();
    if let Some(&asset) = requested.get(url) {
        return asset;
    }
    requested.insert(url.to_owned(), None);
    let url = url.to_owned();
    std::thread::spawn(move || {
        let Some((asset, _)) = image_asset(&url) else {
            return;
        };
        REQUESTED
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get_or_insert_default()
            .insert(url, Some(asset));
        let _ = crate::components::gpui::redraw_view();
    });
    None
}

pub fn show_rich(data: &Value) -> Option<u64> {
    let (title, body) = match data.as_str() {
        Some(text) => ("Equicord", text),
        None => (
            data["title"].as_str().unwrap_or_default(),
            data["body"].as_str().unwrap_or_default(),
        ),
    };
    if title.is_empty() && body.is_empty() {
        return None;
    }
    let [icon, image, color] = ["icon", "image", "color"].map(|key| data[key].as_str().filter(|s| !s.is_empty()));
    if !data["noPersist"].as_bool().unwrap_or(false) {
        persist_entry(title, body, icon, image, color);
    }
    let id = next_id();
    let style = settings_model::value("notifications.useNative");
    let native = desktop::available()
        && match style.as_ref().and_then(Value::as_str) {
            Some("always") => true,
            Some("never") => false,
            _ => !card::focused(),
        };
    if native {
        desktop::show(id, title, body, icon.map(str::to_owned), card::Click::Plugin);
        if !card::focused() {
            card::miss();
        }
        return Some(id);
    }
    if !CARDS.load(Ordering::Relaxed) {
        let display = match (title.is_empty(), body.is_empty()) {
            (false, false) => format!("{title}: {body}"),
            (false, true) => title.to_owned(),
            _ => body.to_owned(),
        };
        show(intern_toast(display));
        return Some(id);
    }
    let card = card::Card {
        id,
        title: intern(title.to_uppercase()),
        body: intern(body.to_owned()),
        icon: None,
        image: None,
        color: color.map(|color| intern(color.to_owned())),
        permanent: data["permanent"].as_bool().unwrap_or(false),
        dismiss_on_click: data["dismissOnClick"].as_bool().unwrap_or(true),
        click: card::Click::Plugin,
    };
    if icon.is_none() && image.is_none() {
        card::push(card);
        return Some(id);
    }
    let [icon, image] = [icon, image].map(|url| url.map(str::to_owned));
    std::thread::spawn(move || {
        card::push(card::Card {
            icon: icon.as_deref().and_then(image_asset).map(|(path, _)| path),
            image: image.as_deref().and_then(image_asset),
            ..card
        });
    });
    Some(id)
}

pub fn log_entries() -> Value {
    datastore::get(None, LOG_KEY)
        .filter(Value::is_array)
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

pub fn delete_entry(id: &str) -> bool {
    let mut entries = datastore::get(None, LOG_KEY)
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let before = entries.len();
    entries.retain(|entry| entry["id"].as_str() != Some(id));
    if entries.len() != before {
        let _ = datastore::set(None, LOG_KEY.to_owned(), Value::Array(entries));
        true
    } else {
        false
    }
}

pub fn clear_log() {
    let _ = datastore::set(None, LOG_KEY.to_owned(), Value::Array(Vec::new()));
}

// Boot warning -> toast helper -> push -> boxed closure -> App::defer -> App::push_effect.
fn locate(image: &Image) -> Result<[usize; 3], String> {
    if image.arm64 {
        return locate_arm64(image);
    }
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
    let [_, .., boxed] = calls(push)[..] else {
        return Err("toast defer not found".to_owned());
    };
    // The boxing helper tail-jumps to App::defer.
    let defer = image
        .function_bounds(boxed)
        .and_then(|(start, end)| {
            Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
                .into_iter()
                .map(|ins| (ins.code(), ins.near_branch_target() as usize))
                .find(|&(code, target)| code == Code::Jmp_rel32_64 && !(start..end).contains(&target))
        })
        .map(|(_, target)| target)
        .ok_or("App::defer not found")?;
    let [push_effect, ..] = calls(defer)[..] else {
        return Err("App::push_effect not found".to_owned());
    };
    Ok([toast, defer, push_effect])
}

fn locate_arm64(image: &Image) -> Result<[usize; 3], String> {
    let sites: Vec<usize> = image
        .find(b"DESKTOP_SECRETS_SESSION_ONLY_WARNING")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("boot warning not unique ({} matches)", sites.len()));
    };
    let (_, end) = image.function_bounds(site).ok_or("boot warning has no bounds")?;
    // The toast call takes toast kind `2` (warning) in w3 shortly before `bl toast`.
    let toast = image
        .calls_in(site, end)
        .into_iter()
        .find_map(|(call_at, target)| {
            let back = call_at.saturating_sub(24).max(site);
            let bytes = image.read(back, call_at - back)?;
            let sets_warning = bytes.as_chunks::<4>().0.iter().enumerate().any(|(i, chunk)| {
                let word = u32::from_le_bytes(*chunk);
                matches!(arm64::decode(word, back + i * 4), Ins::Mov { rd: 3, imm: 2 })
            });
            sets_warning.then_some(target)
        })
        .ok_or("toast helper not found")?;

    // Walk callees from `toast` (handling LLVM AArch64 outlined epilogue/tail-call helpers) to
    // find App::defer, which constructs Effect::Defer (discriminant 4 on the stack) and passes it
    // to App::push_effect.
    let code_range = image.code().map(|c| c.base..c.base + c.size);
    let unwrap_tail = |mut target: usize| -> usize {
        for _ in 0..3 {
            let Some(range) = code_range.as_ref().filter(|r| r.contains(&target)) else {
                break;
            };
            if image.function_bounds(target).is_some_and(|(from, _)| from == target) {
                // Still follow a 1-instruction branch island.
                let Some(bytes) = image.read(target, 4) else { break };
                let word = u32::from_le_bytes(bytes.try_into().unwrap());
                if let Ins::B(dest) = arm64::decode(word, target) {
                    target = dest;
                    continue;
                }
                break;
            }
            let len = (range.end - target).min(40);
            let Some(bytes) = image.read(target, len) else { break };
            let mut jumped = None;
            for (i, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
                let pc = target + i * 4;
                let word = u32::from_le_bytes(*chunk);
                match arm64::decode(word, pc) {
                    Ins::B(dest) => {
                        jumped = Some(dest);
                        break;
                    }
                    Ins::Ret | Ins::Bl(_) | Ins::Blr(_) | Ins::Br(_) => break,
                    _ => {}
                }
            }
            match jumped {
                Some(dest) => target = dest,
                None => break,
            }
        }
        target
    };
    let mut visited = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::from([(toast, 0usize)]);
    let mut found: Vec<(usize, usize)> = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 4 || !visited.insert(func) {
            continue;
        }
        let Some((from, to)) = image.function_bounds(func).filter(|&(from, _)| from == func) else {
            continue;
        };
        let Some(bytes) = image.read(from, to - from) else {
            continue;
        };
        let words: Vec<(usize, Ins)> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(i, chunk)| {
                let at = from + i * 4;
                (at, arm64::decode(u32::from_le_bytes(*chunk), at))
            })
            .collect();
        // App::defer writes discriminant 4 into Effect on the stack, sets x1 = sp (+ imm), and
        // calls or tail-branches to App::push_effect.
        let mut matched = false;
        if words.len() <= 16
            && words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { rd: 8, imm: 4 }))
            && let Some(&(_, Ins::B(push_effect))) = words.last()
            && !(from..to).contains(&push_effect)
        {
            found.push((func, unwrap_tail(push_effect)));
            matched = true;
        }
        if !matched {
            for (i, &(_, ins)) in words.iter().enumerate() {
                if !matches!(ins, Ins::Mov { rd: 8, imm: 4 }) {
                    continue;
                }
                let window = &words[i + 1..words.len().min(i + 7)];
                let passes_sp = window.iter().any(|&(_, w)| {
                    matches!(
                        w,
                        Ins::Add {
                            rd: 1,
                            rn: 31,
                            flags: false,
                            ..
                        }
                    )
                });
                if !passes_sp {
                    continue;
                }
                if let Some(push_effect) = window.iter().find_map(|&(_, w)| match w {
                    Ins::Bl(t) | Ins::B(t) if !(from..to).contains(&t) => Some(unwrap_tail(t)),
                    _ => None,
                }) {
                    found.push((func, push_effect));
                    matched = true;
                    break;
                }
            }
        }
        if matched {
            continue;
        }
        for (_, target) in image.calls_in(from, to) {
            let target = unwrap_tail(target);
            if !(from..to).contains(&target) {
                queue.push_back((target, depth + 1));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    let [(defer, push_effect)] = found[..] else {
        return Err(format!("App::push_effect not unique ({} matches)", found.len()));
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
                let kind = parse_kind(&args[1]);
                show_with_kind(intern_toast(text.to_owned()), kind);
                Ok(Value::Null)
            });
            format!("notifications: hooked at {push_effect:#x}, {}", desktop::install(image))
        }
        Err(err) => format!("notifications: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn reads_image_shapes_from_their_headers() {
        let png = [
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(),
            &[0, 0, 1, 0, 0, 0, 0, 0x80],
        ]
        .concat();
        assert_eq!(super::aspect(&png), Some(0.5));
        assert_eq!(super::aspect(b"GIF89a\x04\0\x02\0"), Some(0.5));
        let jpeg = b"\xff\xd8\xff\xe0\0\x04\0\0\xff\xc0\0\x0b\x08\0\x20\0\x40";
        assert_eq!(super::aspect(jpeg), Some(0.5));
        assert_eq!(super::aspect(b"\xff\xd8\xff"), None);
    }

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
    fn parses_toast_kinds() {
        use serde_json::json;
        assert_eq!(super::parse_kind(&json!(null)), 0);
        assert_eq!(super::parse_kind(&json!(1)), 1);
        assert_eq!(super::parse_kind(&json!(2)), 2);
        assert_eq!(super::parse_kind(&json!(99)), 3);
        assert_eq!(super::parse_kind(&json!("success")), 1);
        assert_eq!(super::parse_kind(&json!("warning")), 2);
        assert_eq!(super::parse_kind(&json!("critical")), 3);
        assert_eq!(super::parse_kind(&json!("danger")), 3);
    }

    #[test]
    fn locates_the_toast_path() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "notifications").addresses("toast_path", found);
        }
    }
}
