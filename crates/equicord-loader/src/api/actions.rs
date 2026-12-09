// What plugins ask Phoenix to do, through Phoenix's own functions. Navigation runs inside the
// account window's Workspace, the rest with the app on the main thread. See docs/re/actions.md.

use core::ffi::c_void;
use core::mem::transmute;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::Mnemonic;
use serde_json::{json, Value};

use crate::api::{gateway, notifications};
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Arch, Image};
use crate::utils::sync::lock;

const WORKSPACE_TYPE: &str = "discord_desktop_workspace::workspace::Workspace";
const LINK_CLOSURE: &str = "discord_desktop_workspace::nav::channel_links::<impl discord_desktop_workspace::workspace::Workspace>::open_channel_link::{{closure}}";
const DM_CLOSURE: &str = "discord_desktop_workspace::nav::nav_core::<impl discord_desktop_workspace::workspace::Workspace>::open_private_channel_with::{{closure}}";
const MUTE_CLOSURE: &str =
    "discord_desktop_voice::voice::mute_toggles::voice_op<discord_desktop_voice::voice::mute_toggles::toggle_mute::{{closure}}";
const DEAFEN_CLOSURE: &str =
    "discord_desktop_voice::voice::mute_toggles::voice_op<discord_desktop_voice::voice::mute_toggles::toggle_deafen::{{closure}}";
// Phoenix's own mute and deafen buttons pass this source.
const TOGGLE_SOURCE: u8 = 1;
const MOST_JOBS: usize = 32;

#[derive(Debug, PartialEq)]
struct Copy {
    new_string: usize,
    write: usize,
    detach: usize,
    allocate: usize,
}

struct Found {
    update: Result<usize, String>,
    show: Result<usize, String>,
    link: Result<usize, String>,
    dm: Result<usize, String>,
    mute: Result<usize, String>,
    deafen: Result<usize, String>,
    copy: Result<Copy, String>,
    open: Result<usize, String>,
}

enum Job {
    Link {
        guild: Option<u64>,
        channel: u64,
        message: Option<u64>,
    },
    Dm(u64),
    Mute,
    Deafen,
    Copy(String),
}

static FOUND: OnceLock<Found> = OnceLock::new();
// The account window's Entity<Workspace> handle: id, ref counts and TypeId, as a WeakEntity.
static WORKSPACE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static CHANNEL: AtomicU64 = AtomicU64::new(0);
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static UPDATE_TRAMPOLINE: Trampoline<Update> = Trampoline::new();
static SHOW_TRAMPOLINE: Trampoline<Show> = Trampoline::new();

// The type-erased App::update_entity: app, &Entity (its id first), type name, its length, closure
// data and vtable. It calls the closure with the data, the leased entity, its Any vtable and the app.
type Update = extern "C-unwind" fn(*mut c_void, *const u64, *const u8, usize, *mut c_void, *const Vtable);
// Workspace::show_channel: workspace, channel, Option<MessageId> as tag and value, &mut Context,
// which is the app followed by the WeakEntity. Every channel the main window opens passes it.
type Show = extern "C-unwind" fn(*mut c_void, u64, u64, u64, *mut c_void);
// Workspace::open_channel_link: workspace, Option<GuildId>, channel, Option<MessageId>, a word the
// native callers fill that 0 works for, &mut Context.
type Link = extern "C-unwind" fn(*mut c_void, u64, u64, u64, u64, u64, u64, *mut c_void);

// Box<dyn FnOnce(&mut Workspace, &mut Context<Workspace>)> for the erased update.
#[repr(C)]
struct Vtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: *const c_void,
    call_mut: *const c_void,
    call: *const c_void,
}

// SAFETY: the vtable contains only immutable function pointers and layout data.
unsafe impl Sync for Vtable {}

static IN_WORKSPACE: Vtable = Vtable {
    drop: 0,
    size: size_of::<Job>(),
    align: align_of::<Job>(),
    call_once: in_workspace as *const c_void,
    call_mut: in_workspace as *const c_void,
    call: in_workspace as *const c_void,
};

extern "C-unwind" fn update_detour(
    app: *mut c_void,
    id: *const u64,
    name: *const u8,
    len: usize,
    data: *mut c_void,
    vtable: *const Vtable,
) {
    // SAFETY: the name and id are the &str and &EntityId Phoenix passes on.
    if len == WORKSPACE_TYPE.len() && unsafe { std::slice::from_raw_parts(name, len) } == WORKSPACE_TYPE.as_bytes() {
        // Entity::update hands its &Entity<T> over as the id and as the closure's second capture.
        // SAFETY: a closure with captures points at them, and the handle is 4 words.
        unsafe {
            if data as usize > 0xffff && data.cast::<*const u64>().add(1).read() == id {
                remember(id.cast::<[u64; 4]>().read());
            }
        }
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { UPDATE_TRAMPOLINE.original() };
    original(app, id, name, len, data, vtable);
}

fn remember(handle: [u64; 4]) {
    for (word, value) in WORKSPACE.iter().zip(handle) {
        word.store(value, Ordering::Relaxed);
    }
}

extern "C-unwind" fn show_detour(workspace: *mut c_void, channel: u64, tag: u64, message: u64, cx: *mut c_void) {
    // SAFETY: Phoenix passes its &mut Context<Workspace>, the app and then the WeakEntity.
    remember(
        unsafe { cx.cast::<[u64; 5]>().read() }[1..]
            .try_into()
            .unwrap_or_default(),
    );
    if CHANNEL.swap(channel, Ordering::Relaxed) != channel || tag == 1 {
        let _ = std::panic::catch_unwind(|| {
            let message = (tag == 1).then(|| message.to_string());
            gateway::emit(
                "equicord:channelSelect",
                &json!({ "channelId": channel.to_string(), "messageId": message }).to_string(),
            );
        });
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { SHOW_TRAMPOLINE.original() };
    original(workspace, channel, tag, message, cx);
}

unsafe extern "C" fn in_workspace(job: *mut Job, workspace: *mut c_void, _vtable: *const c_void, app: *mut c_void) {
    let Some(found) = FOUND.get() else { return };
    // Context<Workspace>. The callees may clone and drop the weak handle, which leaves its count as it was.
    let mut context = [app as u64, 0, 0, 0, 0];
    for (word, value) in context[1..].iter_mut().zip(&WORKSPACE) {
        *word = value.load(Ordering::Relaxed);
    }
    let cx: *mut c_void = context.as_mut_ptr().cast();
    // SAFETY: run() passes a Job it keeps alive for the update, and Phoenix the leased
    // Workspace with its Context, which both functions take as their callers do.
    unsafe {
        match (&*job, &found.link, &found.dm) {
            (
                Job::Link {
                    guild,
                    channel,
                    message,
                },
                Ok(link),
                _,
            ) => {
                let link: Link = transmute(*link);
                link(
                    workspace,
                    guild.is_some() as u64,
                    guild.unwrap_or(0),
                    *channel,
                    message.is_some() as u64,
                    message.unwrap_or(0),
                    0,
                    cx,
                );
            }
            (Job::Dm(user), _, Ok(dm)) => {
                let dm: extern "C-unwind" fn(*mut c_void, u64, *mut c_void) = transmute(*dm);
                dm(workspace, *user, cx);
            }
            _ => {}
        }
    }
}

fn run(app: *mut c_void) {
    let jobs = std::mem::take(&mut *lock(&JOBS));
    let Some(found) = FOUND.get() else { return };
    for mut job in jobs {
        // SAFETY: on the main thread with &mut App, as Phoenix calls each of these.
        unsafe {
            match (&mut job, &found.update, &found.mute, &found.deafen, &found.copy) {
                (Job::Link { .. } | Job::Dm(_), Ok(update), ..) => {
                    let workspace = WORKSPACE[0].load(Ordering::Relaxed);
                    let update: Update = transmute(*update);
                    update(
                        app,
                        &workspace,
                        WORKSPACE_TYPE.as_ptr(),
                        WORKSPACE_TYPE.len(),
                        (&raw mut job).cast(),
                        &IN_WORKSPACE,
                    );
                }
                (Job::Mute, _, Ok(toggle), ..) | (Job::Deafen, _, _, Ok(toggle), _) => {
                    let toggle: extern "C-unwind" fn(u8, *mut c_void) = transmute(*toggle);
                    toggle(TOGGLE_SOURCE, app);
                }
                (Job::Copy(text), .., Ok(copy)) => {
                    // ClipboardItem takes the String over, so it lives in Phoenix's allocator.
                    let allocate: extern "C-unwind" fn(usize, usize) -> *mut u8 = transmute(copy.allocate);
                    let bytes = if text.is_empty() {
                        core::ptr::NonNull::dangling().as_ptr()
                    } else {
                        allocate(text.len(), 1)
                    };
                    if bytes.is_null() {
                        continue;
                    }
                    core::ptr::copy_nonoverlapping(text.as_ptr(), bytes, text.len());
                    let string = [text.len(), bytes as usize, text.len()];
                    let (mut item, mut task) = ([0usize; 3], [0usize; 8]);
                    let new_string: extern "C-unwind" fn(*mut [usize; 3], *const [usize; 3]) =
                        transmute(copy.new_string);
                    new_string(&mut item, &string);
                    let write: extern "C-unwind" fn(*mut [usize; 8], *mut c_void, *const [usize; 3]) =
                        transmute(copy.write);
                    write(&mut task, app, &item);
                    let detach: extern "C-unwind" fn(*const [usize; 8], *mut c_void, *const super::Location) =
                        transmute(copy.detach);
                    detach(&task, app, &super::LOCATION);
                }
                _ => {}
            }
        }
    }
}

fn queue(job: Job) -> Result<Value, String> {
    let mut jobs = lock(&JOBS);
    if jobs.len() >= MOST_JOBS {
        return Err("too many actions are waiting for the main thread".to_owned());
    }
    jobs.push(job);
    notifications::on_app(run).map_err(|refused| match refused {
        notifications::AppRefusal::NotHooked => {
            "App::push_effect is not hooked, nothing runs on the main thread".to_owned()
        }
        notifications::AppRefusal::Full => "too many tasks are waiting for the main thread".to_owned(),
    })?;
    Ok(Value::Null)
}

fn open_url(open: usize, url: String) {
    std::thread::spawn(move || {
        let string = [url.len(), url.as_ptr() as usize, url.len()];
        // SAFETY: GPUI's Windows open_target borrows the String and calls ShellExecuteW, as its
        // background task does. A null result is Ok.
        let open: extern "C-unwind" fn(*const [usize; 3]) -> usize = unsafe { transmute(open) };
        if open(&string) != 0 {
            crate::log("actions: the browser did not open the URL");
        }
    });
}

fn located<T>(found: &Result<T, String>, name: &str) -> Result<(), String> {
    found
        .as_ref()
        .map(|_| ())
        .map_err(|err| format!("{name} is not available on this build: {err}"))
}

pub fn call(name: &str, args: &Value) -> Result<Value, String> {
    let id = |at: usize| {
        args[at]
            .as_str()
            .and_then(|text| text.parse::<u64>().ok())
            .filter(|&id| id != 0)
            .ok_or_else(|| format!("{name}: argument {} is not a Discord id", at + 1))
    };
    let text = |at: usize| {
        args[at]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{name}: argument {} is not a string", at + 1))
    };
    let guild = |at: usize| match args[at] {
        Value::Null => Ok(None),
        _ => id(at).map(Some),
    };
    let found = FOUND
        .get()
        .ok_or_else(|| format!("{name} is not available, Phoenix was not searched"));
    let navigation = |found: &Found| -> Result<(), String> {
        located(&found.update, name)?;
        located(&found.show, name)?;
        located(&found.link, name)?;
        match WORKSPACE[0].load(Ordering::Relaxed) {
            0 => Err(format!("{name}: no account window yet")),
            _ => Ok(()),
        }
    };
    match name {
        "getChannelId" => Ok(match CHANNEL.load(Ordering::Relaxed) {
            0 => Value::Null,
            channel => json!(channel.to_string()),
        }),
        "openChannel" => {
            let (channel, guild) = (id(0)?, guild(1)?);
            navigation(found?)?;
            queue(Job::Link {
                guild,
                channel,
                message: None,
            })
        }
        "jumpToMessage" => {
            let (channel, message, guild) = (id(0)?, id(1)?, guild(2)?);
            navigation(found?)?;
            queue(Job::Link {
                guild,
                channel,
                message: Some(message),
            })
        }
        "openDm" => {
            let user = id(0)?;
            let found = found?;
            navigation(found)?;
            located(&found.dm, name)?;
            queue(Job::Dm(user))
        }
        "toggleSelfMute" => {
            located(&found?.mute, name)?;
            queue(Job::Mute)
        }
        "toggleSelfDeaf" => {
            located(&found?.deafen, name)?;
            queue(Job::Deafen)
        }
        "copyToClipboard" => {
            let text = text(0)?;
            located(&found?.copy, name)?;
            queue(Job::Copy(text))
        }
        "openUrl" => {
            let url = text(0)?;
            if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(char::is_control) {
                return Err(format!("{name}: only http and https URLs open"));
            }
            let found = found?;
            located(&found.open, name)?;
            if let Ok(open) = found.open {
                open_url(open, url);
            }
            Ok(Value::Null)
        }
        _ => Err(format!("{name} is not an action")),
    }
}

fn returns(image: &Image, function: usize) -> bool {
    let Some((start, end)) = image.function_bounds(function) else {
        return false;
    };
    match image.arch {
        Arch::X64 => image
            .decoder(start, end - start)
            .is_some_and(|decoder| decoder.into_iter().any(|ins| ins.mnemonic() == Mnemonic::Ret)),
        Arch::Arm64 => image.read(start, end - start).is_some_and(|bytes| {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .any(|(i, word)| matches!(arm64::decode(u32::from_le_bytes(*word), start + i * 4), Ins::Ret))
        }),
    }
}

fn caller_functions(image: &Image, function: usize) -> Vec<usize> {
    let mut callers: Vec<usize> = image
        .callers(function)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    callers
}

// The erased update_entity is the first call after nearly every load of the Workspace type name.
// The other common one is the type mismatch panic, which never returns.
fn locate_update(image: &Image) -> Result<usize, String> {
    let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
    for site in image.string_refs(WORKSPACE_TYPE.as_bytes()) {
        if let Some(&target) = image.calls_after(site).first() {
            *uses.entry(target).or_default() += 1;
        }
    }
    let mut ranked: Vec<(usize, usize)> = uses
        .into_iter()
        .filter(|&(target, _)| returns(image, target))
        .map(|(target, count)| (count, target))
        .collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    match ranked[..] {
        [] => Err("update_entity not found after the Workspace type name".to_owned()),
        [(_, update)] => Ok(update),
        [(first, update), (second, _), ..] if first >= 2 * second => Ok(update),
        [(first, _), (second, _), ..] => Err(format!("update_entity not clear ({first} uses against {second})")),
    }
}

// The navigation select op logs at columns 26 and 44 of ops/navigation.rs. Small wrappers
// call it, and show_channel is the one function that calls several of them.
fn locate_show(image: &Image) -> Result<usize, String> {
    let file = b"ops/navigation.rs";
    let logged = image.functions_at_column(file, 44);
    let selects: Vec<usize> = image
        .functions_at_column(file, 26)
        .into_iter()
        .filter(|function| logged.contains(function))
        .map(|(start, _)| start)
        .collect();
    let select = unique(selects, "navigation select op")?;
    let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
    for wrapper in caller_functions(image, select) {
        for caller in caller_functions(image, wrapper) {
            *uses.entry(caller).or_default() += 1;
        }
    }
    unique(
        uses.into_iter()
            .filter(|&(_, count)| count >= 3)
            .map(|(caller, _)| caller)
            .collect(),
        "show_channel",
    )
}

// From the async closure's type name, up through the functions that only it calls,
// to the first one with several callers: the entry Phoenix's buttons call.
fn climb(image: &Image, closure: &str) -> Result<usize, String> {
    let starts: Vec<usize> = image
        .string_refs(closure.as_bytes())
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let mut function = unique(starts, "closure type name")?;
    for _ in 0..8 {
        match caller_functions(image, function)[..] {
            [caller] => function = caller,
            _ => return Ok(function),
        }
    }
    Err(format!("no entry above {function:#x}"))
}

// "Copied to clipboard." follows ClipboardItem::new_string, App::write_to_clipboard and the
// task's detach_and_log_err wherever Phoenix copies plain text.
fn locate_copy(image: &Image) -> Result<Copy, String> {
    let mut triples: BTreeMap<[usize; 3], usize> = BTreeMap::new();
    for site in image.string_refs(b"Copied to clipboard.") {
        let Some(start) = image.function_start(site) else {
            continue;
        };
        let calls: Vec<usize> = image.calls_in(start, site).into_iter().map(|(_, to)| to).collect();
        if let [.., new_string, write, detach] = calls[..] {
            *triples.entry([new_string, write, detach]).or_default() += 1;
        }
    }
    let shared: Vec<[usize; 3]> = triples
        .into_iter()
        .filter(|&(_, count)| count >= 2)
        .map(|(triple, _)| triple)
        .collect();
    let [new_string, write, detach] = unique(shared, "clipboard write")?;
    // The entry's allocation is the most used function new_string calls.
    let allocate = image
        .function_bounds(new_string)
        .map(|(start, end)| image.calls_in(start, end))
        .unwrap_or_default()
        .into_iter()
        .map(|(_, target)| target)
        .filter(|&target| returns(image, target) && image.function_bounds(target).is_some_and(|(s, e)| e - s > 1))
        .max_by_key(|&target| image.call_refs(target).len())
        .ok_or("allocator not found in ClipboardItem::new_string")?;
    Ok(Copy {
        new_string,
        write,
        detach,
        allocate,
    })
}

// GPUI's Windows open_target reports "Unable to open target: ", as does its reveal in folder.
fn locate_open(image: &Image) -> Result<usize, String> {
    let reveal: Vec<usize> = image
        .string_refs(b"No parent folder found")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let starts: Vec<usize> = image
        .find(b"Unable to open target: ")
        .into_iter()
        // The format template starts with the piece's length byte.
        .flat_map(|at| image.lea_refs(at - 1))
        .filter_map(|site| image.function_start(site))
        .filter(|start| !reveal.contains(start))
        .collect();
    unique(starts, "open_target")
}

fn locate(image: &Image) -> Found {
    Found {
        update: locate_update(image),
        show: locate_show(image),
        link: climb(image, LINK_CLOSURE),
        dm: climb(image, DM_CLOSURE),
        mute: climb(image, MUTE_CLOSURE),
        deafen: climb(image, DEAFEN_CLOSURE),
        copy: locate_copy(image),
        open: locate_open(image),
    }
}

pub fn install(image: &Image) -> String {
    let found = FOUND.get_or_init(|| locate(image));
    let mut lines = Vec::new();
    if let (Ok(update), Ok(show)) = (&found.update, &found.show) {
        // SAFETY: both targets start the located functions, and each detour forwards every
        // argument they take.
        let hooked = unsafe {
            Hook::install(*update, &UPDATE_TRAMPOLINE, update_detour)
                .and_then(|_| Hook::install(*show, &SHOW_TRAMPOLINE, show_detour))
        };
        lines.push(match hooked {
            Ok(_) => format!("navigation hooked at {update:#x} and {show:#x}"),
            Err(err) => format!("navigation hook failed: {err}"),
        });
    }
    let results: [(&str, Result<usize, &String>); 8] = [
        ("update_entity", found.update.as_ref().copied()),
        ("show_channel", found.show.as_ref().copied()),
        ("open_channel_link", found.link.as_ref().copied()),
        ("open dm", found.dm.as_ref().copied()),
        ("toggle mute", found.mute.as_ref().copied()),
        ("toggle deafen", found.deafen.as_ref().copied()),
        ("clipboard write", found.copy.as_ref().map(|copy| copy.write)),
        ("open url", found.open.as_ref().copied()),
    ];
    for (name, result) in results {
        lines.push(match result {
            Ok(at) => format!("{name} at {at:#x}"),
            Err(err) => format!("{name} off: {err}"),
        });
    }
    format!("actions: {}", lines.join(", "))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn arguments_are_checked_before_anything_runs() {
        let call = |name: &str, args: serde_json::Value| super::call(name, &args).unwrap_err();
        assert_eq!(
            call("openChannel", json!(["general"])),
            "openChannel: argument 1 is not a Discord id"
        );
        assert_eq!(
            call("jumpToMessage", json!(["1", "0"])),
            "jumpToMessage: argument 2 is not a Discord id"
        );
        assert_eq!(
            call("openChannel", json!(["1", "x"])),
            "openChannel: argument 2 is not a Discord id"
        );
        assert_eq!(
            call("openUrl", json!(["file:///C:/Windows"])),
            "openUrl: only http and https URLs open"
        );
        assert_eq!(
            call("openUrl", json!(["https://a\nb"])),
            "openUrl: only http and https URLs open"
        );
        assert_eq!(
            call("copyToClipboard", json!([1])),
            "copyToClipboard: argument 1 is not a string"
        );
        assert_eq!(call("launchMissiles", json!([])), "launchMissiles is not an action");
    }

    #[test]
    fn locates_the_actions() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = super::locate(&image);
        let copy = found.copy.unwrap();
        let mut pins = Pins::open(&image, "actions");
        pins.address("update_entity", found.update.unwrap());
        pins.address("show_channel", found.show.unwrap());
        pins.address("open_channel_link", found.link.unwrap());
        pins.address("open_dm", found.dm.unwrap());
        pins.address("toggle_mute", found.mute.unwrap());
        pins.address("toggle_deafen", found.deafen.unwrap());
        pins.addresses("clipboard", [copy.new_string, copy.write, copy.detach, copy.allocate]);
        pins.address("open_target", found.open.unwrap());
    }

    // Only Windows runs the actions so far. These are the entries the other builds share.
    #[test]
    fn locates_the_shared_entries_on_linux_and_macos() {
        for variable in ["EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::locate(&image);
            let mut pins = Pins::open(&image, "actions");
            let entry = |found: Result<usize, String>| found.unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("show_channel", entry(found.show));
            pins.address("open_channel_link", entry(found.link));
            pins.address("open_dm", entry(found.dm));
            pins.address("toggle_mute", entry(found.mute));
            pins.address("toggle_deafen", entry(found.deafen));
        }
    }
}
