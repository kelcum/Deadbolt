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
const GUILD_CLOSURE: &str = "discord_desktop_workspace::nav::workspace_new::<impl discord_desktop_workspace::workspace::Workspace>::select_guild_after::{{closure}}";
const JOIN_CLOSURE: &str = "discord_desktop_voice::voice::op_runner::run<discord_desktop_voice::voice::joins::select_voice_channel<discord_desktop_voice::voice::joins::switch_to_voice_channel::{{closure}}>";
const LEAVE_CLOSURE: &str = "discord_desktop_voice::voice::op_runner::run<discord_desktop_voice::voice::op_runner::account_op_then<discord_desktop_voice::voice::watch_and_leave::op_offering_feedback<discord_desktop_voice::voice::watch_and_leave::disconnect::{{closure}}>";
const MOST_SOUNDS_IN_OTHER_TABLES: usize = 32;
const STATUSES: [&str; 4] = ["online", "idle", "dnd", "invisible"];
// CustomStatus clear_after: today, 4 hours, 1 hour, 30 minutes. Anything else never clears.
const CLEAR_AFTER: [&str; 4] = ["today", "4h", "1h", "30m"];
// Phoenix plays its own sounds at this share of the sound volume setting.
const SOUND_VOLUME: f32 = 0.4;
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

// The Workspace's Entity<RouteModel> offset, Entity::read and the Option<GuildId> offset in it.
#[derive(Debug, PartialEq)]
struct Route {
    read: usize,
    model: usize,
    guild: usize,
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
    select_guild: Result<usize, String>,
    route: Result<Route, String>,
    join: Result<usize, String>,
    leave: Result<usize, String>,
    session: Result<usize, String>,
    status: Result<usize, String>,
    custom: Result<usize, String>,
    sound: Result<usize, String>,
    play: Result<usize, String>,
    sounds: Result<Vec<String>, String>,
}

struct Emoji {
    id: Option<u64>,
    name: String,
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
    Join(u64),
    Leave,
    Status {
        status: u8,
        expires: Option<u64>,
    },
    CustomStatus {
        text: String,
        emoji: Option<Emoji>,
        clear: u8,
    },
    Sound(String),
    Audio(Vec<u8>, f32),
    ReadClipboard(Box<dyn FnOnce(Option<String>) + Send>),
}

static FOUND: OnceLock<Found> = OnceLock::new();
static GUILD: AtomicU64 = AtomicU64::new(0);
static SELECT_GUILD_TRAMPOLINE: Trampoline<SelectGuild> = Trampoline::new();
// The account window's Entity<Workspace> handle: id, ref counts and TypeId, as a WeakEntity.
static WORKSPACE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static CHANNEL: AtomicU64 = AtomicU64::new(0);
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static UPDATE_TRAMPOLINE: Trampoline<Update> = Trampoline::new();
static SHOW_TRAMPOLINE: Trampoline<Show> = Trampoline::new();

// The type-erased App::update_entity: app, &Entity (its id first), type name, its length, closure
// data and vtable. It calls the closure with the data, the leased entity, its Any vtable and the app.
pub type Update = extern "C-unwind" fn(*mut c_void, *const u64, *const u8, usize, *mut c_void, *const Vtable);
// Workspace::show_channel: workspace, channel, Option<MessageId> as tag and value, &mut Context,
// which is the app followed by the WeakEntity. Every channel the main window opens passes it.
type Show = extern "C-unwind" fn(*mut c_void, u64, u64, u64, *mut c_void);
// Workspace::open_channel_link: workspace, Option<GuildId>, channel, Option<MessageId>, a word the
// native callers fill that 0 works for, &mut Context.
type Link = extern "C-unwind" fn(*mut c_void, u64, u64, u64, u64, u64, u64, *mut c_void);
// Workspace::select_guild_after: workspace, Option<GuildId>, a bool that reselects the same
// guild, &mut Context.
type SelectGuild = extern "C-unwind" fn(*mut c_void, u64, u64, u64, *mut c_void);
// The account session keeps its libdiscord client, an Arc, at this offset. Ops take &Arc<Client>.
const SESSION_CLIENT: usize = 0x20;
// Custom status analytics name the prompt the status came from, this is none.
const NO_PROMPT: u8 = 0xff;
const NEVER_CLEAR: u8 = 0xff;

// Box<dyn FnOnce(&mut Workspace, &mut Context<Workspace>)> for the erased update.
#[repr(C)]
pub struct Vtable {
    pub drop: usize,
    pub size: usize,
    pub align: usize,
    pub call_once: *const c_void,
    pub call_mut: *const c_void,
    pub call: *const c_void,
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
    // SAFETY: as above, the app comes first.
    guild_changed(workspace, unsafe { cx.cast::<*mut c_void>().read() });
}

extern "C-unwind" fn select_guild_detour(workspace: *mut c_void, tag: u64, guild: u64, again: u64, cx: *mut c_void) {
    // SAFETY: set before the entry is patched.
    let original = unsafe { SELECT_GUILD_TRAMPOLINE.original() };
    original(workspace, tag, guild, again, cx);
    // SAFETY: Phoenix passes its &mut Context<Workspace>, the app first.
    guild_changed(workspace, unsafe { cx.cast::<*mut c_void>().read() });
}

// Reads the window's guild out of its RouteModel, as select_guild_after does, and reports a change.
fn guild_changed(workspace: *mut c_void, app: *mut c_void) {
    let Some(Ok(route)) = FOUND.get().map(|found| &found.route) else {
        return;
    };
    // SAFETY: the Workspace is leased to the caller, which owns the RouteModel entity, and
    // Entity::read takes it with the app and returns the model.
    let guild = unsafe {
        let read: extern "C-unwind" fn(*mut c_void, *mut c_void) -> *const u8 = transmute(route.read);
        let model = read(workspace.cast::<u8>().add(route.model).cast(), app);
        match model.add(route.guild).cast::<u64>().read() {
            1 => model.add(route.guild + 8).cast::<u64>().read(),
            _ => 0,
        }
    };
    if GUILD.swap(guild, Ordering::Relaxed) != guild {
        let _ = std::panic::catch_unwind(|| {
            let guild = (guild != 0).then(|| guild.to_string());
            gateway::emit("equicord:guildSelect", &json!({ "guildId": guild }).to_string());
        });
    }
}

// Phoenix frees what it is handed, so the bytes have to come from its allocator.
fn phoenix_bytes(copy: &Copy, bytes: &[u8]) -> *mut u8 {
    if bytes.is_empty() {
        return core::ptr::NonNull::dangling().as_ptr();
    }
    // SAFETY: __rust_alloc(size, align), as new_string calls it.
    unsafe {
        let allocate: extern "C-unwind" fn(usize, usize) -> *mut u8 = transmute(copy.allocate);
        let at = allocate(bytes.len(), 1);
        if !at.is_null() {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
        }
        at
    }
}

// The account session's libdiscord client, &Arc<Client>, or null when nobody is signed in.
fn client(session: usize, app: *mut c_void) -> *const c_void {
    let session = lookup(session, app);
    if session.is_null() {
        return core::ptr::null();
    }
    // SAFETY: the session keeps its client at this offset.
    unsafe { session.add(SESSION_CLIENT).cast() }
}

fn lookup(session: usize, app: *mut c_void) -> *const u8 {
    // SAFETY: the session lookup takes the app and returns an Option<&Session>.
    let session: extern "C-unwind" fn(*mut c_void) -> *const u8 = unsafe { transmute(session) };
    session(app)
}

// The signed in account's &Session, null when nobody is signed in or the lookup is missing. Main
// thread only.
pub fn session(app: *mut c_void) -> *const u8 {
    match FOUND.get().map(|found| &found.session) {
        Some(Ok(session)) => lookup(*session, app),
        _ => core::ptr::null(),
    }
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
        if let Job::ReadClipboard(done) = job {
            done(crate::components::gpui::read_clipboard(app));
            continue;
        }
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
                    // ClipboardItem takes the String over.
                    let bytes = phoenix_bytes(copy, text.as_bytes());
                    if bytes.is_null() {
                        continue;
                    }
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
                (Job::Join(channel), ..) => {
                    if let Ok(join) = found.join {
                        let join: extern "C-unwind" fn(u64, *mut c_void) = transmute(join);
                        join(*channel, app);
                    }
                }
                (Job::Leave, ..) => {
                    if let Ok(leave) = found.leave {
                        // Phoenix's leave button names its op "leave voice".
                        let label = "leave voice";
                        let leave: extern "C-unwind" fn(*mut c_void, *const u8, usize) = transmute(leave);
                        leave(app, label.as_ptr(), label.len());
                    }
                }
                (Job::Status { status, expires }, ..) => {
                    let (Ok(session), Ok(set)) = (&found.session, &found.status) else {
                        continue;
                    };
                    let client = client(*session, app);
                    if client.is_null() {
                        crate::log("actions: no account is signed in, the status was not set");
                        continue;
                    }
                    // Ready(Option<presence error>), whose None is a first dword of -1.
                    let mut result = [u64::MAX; 16];
                    let set: extern "C-unwind" fn(*mut [u64; 16], *const c_void, u8, u64, u64, u64) = transmute(*set);
                    set(
                        &mut result,
                        client,
                        *status,
                        expires.is_some() as u64,
                        expires.unwrap_or(0),
                        0,
                    );
                    if result[0] as u32 != u32::MAX {
                        crate::log(&format!("actions: set_status returned {:#x}", result[0]));
                    }
                }
                (Job::CustomStatus { text, emoji, clear }, ..) => {
                    let (Ok(session), Ok(set)) = (&found.session, &found.custom) else {
                        continue;
                    };
                    let client = client(*session, app);
                    if client.is_null() {
                        crate::log("actions: no account is signed in, the custom status was not set");
                        continue;
                    }
                    // The emoji's name is an Arc<str>, which the op only copies out of: the two counts, then the text.
                    let name: Vec<u8> = emoji
                        .iter()
                        .flat_map(|emoji| [0u8; 16].into_iter().chain(emoji.name.bytes()))
                        .collect();
                    let emoji = emoji.as_ref().map(|emoji| {
                        [
                            emoji.id.is_some() as usize,
                            emoji.id.unwrap_or(0) as usize,
                            name.as_ptr() as usize,
                            emoji.name.len(),
                        ]
                    });
                    let set: extern "C-unwind" fn(
                        *const c_void,
                        *const u8,
                        usize,
                        *const [usize; 4],
                        u8,
                        u8,
                        *const u8,
                        usize,
                    ) = transmute(*set);
                    set(
                        client,
                        text.as_ptr(),
                        text.len(),
                        emoji.as_ref().map_or(core::ptr::null(), |emoji| emoji),
                        *clear,
                        NO_PROMPT,
                        core::ptr::NonNull::<u64>::dangling().as_ptr().cast(),
                        0,
                    );
                }
                (Job::Sound(name), ..) => {
                    if let Ok(sound) = found.sound {
                        let sound: extern "C-unwind" fn(*const u8, usize, *mut c_void) = transmute(sound);
                        sound(name.as_ptr(), name.len(), app);
                    }
                }
                (Job::Audio(bytes, volume), .., Ok(copy)) => {
                    let Ok(play) = found.play else { continue };
                    // The sound thread takes a Vec<u8> over and decodes it.
                    let at = phoenix_bytes(copy, bytes);
                    if at.is_null() {
                        continue;
                    }
                    let mut data = [bytes.len(), at as usize, bytes.len()];
                    let name = "equicord";
                    let play: extern "C-unwind" fn(*const u8, usize, *mut [usize; 3], f32, u8) = transmute(play);
                    play(name.as_ptr(), name.len(), &mut data, *volume, 0);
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

// The guild open in the main window, 0 for none.
pub fn guild() -> u64 {
    GUILD.load(Ordering::Relaxed)
}

// The channel open in the main window, 0 for none.
pub fn channel() -> u64 {
    CHANNEL.load(Ordering::Relaxed)
}

pub fn updater() -> Option<usize> {
    FOUND.get()?.update.as_ref().ok().copied()
}

pub fn workspace() -> Option<[u64; 4]> {
    let handle = WORKSPACE.each_ref().map(|word| word.load(Ordering::Relaxed));
    (handle[0] != 0).then_some(handle)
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
        "getGuildId" => Ok(match GUILD.load(Ordering::Relaxed) {
            0 => Value::Null,
            guild => json!(guild.to_string()),
        }),
        "getVoiceChannelId" => {
            let user = crate::api::stores::query("currentUser", &[])?;
            let state = crate::api::stores::query("voiceState", &[user["id"].clone()])?;
            Ok(state["channel_id"].clone())
        }
        "joinVoiceChannel" => {
            let channel = id(0)?;
            located(&found?.join, name)?;
            queue(Job::Join(channel))
        }
        "leaveVoiceChannel" => {
            located(&found?.leave, name)?;
            queue(Job::Leave)
        }
        "setStatus" => {
            let status = STATUSES
                .iter()
                .position(|&status| args[0].as_str() == Some(status))
                .ok_or_else(|| format!("{name}: argument 1 is not one of {}", STATUSES.join(", ")))?;
            let expires = match &args[1] {
                Value::Null => None,
                ms => Some(
                    ms.as_u64()
                        .filter(|&ms| ms > 0)
                        .ok_or_else(|| format!("{name}: argument 2 is not a positive number of milliseconds"))?,
                ),
            };
            let found = found?;
            located(&found.session, name)?;
            located(&found.status, name)?;
            queue(Job::Status {
                status: status as u8,
                expires,
            })
        }
        "setCustomStatus" => {
            let text = text(0)?;
            let emoji = match &args[1] {
                Value::Null => None,
                Value::String(emoji) => Some(Emoji {
                    id: None,
                    name: emoji.clone(),
                }),
                emoji => Some(Emoji {
                    id: Some(
                        emoji["id"]
                            .as_str()
                            .and_then(|id| id.parse().ok())
                            .ok_or_else(|| format!("{name}: the emoji has no id"))?,
                    ),
                    name: emoji["name"].as_str().unwrap_or_default().to_owned(),
                }),
            };
            let clear = match &args[2] {
                Value::Null => NEVER_CLEAR,
                after => CLEAR_AFTER
                    .iter()
                    .position(|&choice| after.as_str() == Some(choice))
                    .ok_or_else(|| format!("{name}: clearAfter is not one of {}", CLEAR_AFTER.join(", ")))?
                    as u8,
            };
            let found = found?;
            located(&found.session, name)?;
            located(&found.custom, name)?;
            queue(Job::CustomStatus { text, emoji, clear })
        }
        "soundNames" => Ok(json!(found?
            .sounds
            .as_ref()
            .map_err(|err| format!("{name} is not available on this build: {err}"))?)),
        "playSound" => {
            let sound = text(0)?;
            let found = found?;
            if found.sounds.as_ref().is_ok_and(|sounds| !sounds.contains(&sound)) {
                return Err(format!("{name}: Phoenix has no sound {sound}"));
            }
            located(&found.sound, name)?;
            queue(Job::Sound(sound))
        }
        "getText" | "setText" | "insertText" => crate::api::composer::call(name, args),
        _ => Err(format!("{name} is not an action")),
    }
}

// Actions that answer later. done runs once, on some thread.
pub fn call_async(name: &str, args: &Value, done: impl FnOnce(Result<Value, String>) + Send + 'static) {
    let found = FOUND
        .get()
        .ok_or_else(|| format!("{name} is not available, Phoenix was not searched"));
    match name {
        "readClipboard" => {
            if let Err(err) = found {
                return done(Err(err));
            }
            if lock(&JOBS).len() >= MOST_JOBS {
                return done(Err("too many actions are waiting for the main thread".to_owned()));
            }
            if let Err(err) = queue(Job::ReadClipboard(Box::new(move |text| done(Ok(json!(text)))))) {
                crate::log(&format!("actions: {err}"));
            }
        }
        "playAudio" => {
            let volume = args[1].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32 * SOUND_VOLUME;
            if let Err(err) = found.and_then(|found| {
                located(&found.play, name)?;
                located(&found.copy, name)
            }) {
                return done(Err(err));
            }
            let play = move |bytes: Vec<u8>| queue(Job::Audio(bytes, volume)).map(|_| Value::Null);
            match &args[0] {
                Value::String(url) if url.starts_with("https://") => {
                    let name = name.to_owned();
                    let request = json!({ "method": "GET", "path": url, "headers": {} });
                    crate::api::rest::external(&request, move |response| {
                        done(match response {
                            Ok(response) if (200..300).contains(&response.status) => play(response.bytes),
                            Ok(response) => Err(format!(
                                "{name}: the audio request failed with status {}",
                                response.status
                            )),
                            Err(err) => Err(format!("{name}: {err}")),
                        })
                    });
                }
                Value::Array(bytes) => done(
                    bytes
                        .iter()
                        .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                        .collect::<Option<Vec<u8>>>()
                        .ok_or_else(|| format!("{name}: the audio is not bytes"))
                        .and_then(play),
                ),
                _ => done(Err(format!("{name}: argument 1 is not an https URL or bytes"))),
            }
        }
        _ => done(Err(format!("{name} is not an action"))),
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
    let mut starts: Vec<usize> = image
        .string_refs(closure.as_bytes())
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    if starts.is_empty() {
        return Err("closure type name not found".to_owned());
    }
    // An async fn with several closures names the same type in each, and they share the entry.
    let mut entries = Vec::new();
    'closures: for mut function in starts {
        for _ in 0..8 {
            match caller_functions(image, function)[..] {
                [caller] => function = caller,
                _ => {
                    entries.push(function);
                    continue 'closures;
                }
            }
        }
        return Err(format!("no entry above {function:#x}"));
    }
    unique(entries, "closure entry")
}

fn first_call(image: &Image, function: usize) -> Result<usize, String> {
    let (start, end) = image
        .function_bounds(function)
        .ok_or_else(|| format!("{function:#x} has no bounds"))?;
    image
        .calls_in(start, end)
        .into_iter()
        .map(|(_, target)| target)
        .find(|target| !(start..end).contains(target))
        .ok_or_else(|| format!("{function:#x} calls nothing"))
}

// select_guild_after first asks for the window's current guild, a getter that reads it out of the
// Workspace's RouteModel entity: `add rcx, model; call read; mov rcx, [rax + guild]`.
fn locate_route(image: &Image, select: usize) -> Result<Route, String> {
    if !matches!(image.arch, Arch::X64) {
        return Err("only read on x64".to_owned());
    }
    let getter = first_call(image, select)?;
    let decoder = image.decoder(getter, 0x40).ok_or("guild getter unreadable")?;
    let (mut model, mut read) = (None, None);
    for ins in decoder {
        match ins.mnemonic() {
            Mnemonic::Add if model.is_none() && ins.op0_register() == iced_x86::Register::RCX => {
                model = Some(ins.immediate32() as usize)
            }
            Mnemonic::Call if read.is_none() => read = Some(ins.near_branch_target() as usize),
            Mnemonic::Mov if read.is_some() && ins.memory_base() == iced_x86::Register::RAX => {
                return match model {
                    Some(model) => Ok(Route {
                        read: read.unwrap_or_default(),
                        model,
                        guild: ins.memory_displacement64() as usize,
                    }),
                    None => Err("guild getter has no RouteModel offset".to_owned()),
                };
            }
            Mnemonic::Ret => break,
            _ => {}
        }
    }
    Err(format!("guild getter at {getter:#x} not understood"))
}

// Two functions log at column 25 of ops/status_expiry.rs, set_status and the expiry check, and
// each calls the other. set_status reports "user_status_updated".
fn locate_status(image: &Image) -> Result<usize, String> {
    let reporters: Vec<usize> = image
        .string_refs(b"user_status_updated")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let reporter = unique(reporters, "status report")?;
    let reporting = image
        .functions_at_column(b"ops/status_expiry.rs", 25)
        .into_iter()
        .filter(|&(start, end)| image.calls_in(start, end).iter().any(|&(_, target)| target == reporter))
        .map(|(start, _)| start)
        .collect();
    unique(reporting, "set_status")
}

// CustomStatus::save's op reports clear_after (TODAY, DONT_CLEAR, ...) through one function
// that only the op calls.
fn locate_custom_status(image: &Image) -> Result<usize, String> {
    let reporters: Vec<usize> = image
        .string_refs(b"DONT_CLEAR")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let reporter = unique(reporters, "custom status report")?;
    unique(caller_functions(image, reporter), "set_custom_status")
}

fn locate_sound(image: &Image) -> Result<usize, String> {
    let starts = image
        .string_refs(b"voice sound: off")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    unique(starts, "play_voice_sound")
}

// play_voice_sound and the notification sound share the call that hands a sound to the sound
// thread, the one of their shared callees with the fewest callers.
fn locate_play(image: &Image, sound: usize) -> Result<usize, String> {
    let notification = unique(
        image
            .string_refs(b"notification sound: playing")
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect(),
        "notification sound",
    )?;
    let callees = |function: usize| -> Vec<usize> {
        image
            .function_bounds(function)
            .map(|(start, end)| {
                image
                    .calls_in(start, end)
                    .into_iter()
                    .map(|(_, target)| target)
                    .collect()
            })
            .unwrap_or_default()
    };
    let other = callees(notification);
    let mut shared: Vec<(usize, usize)> = callees(sound)
        .into_iter()
        .filter(|target| other.contains(target))
        .map(|target| (caller_functions(image, target).len(), target))
        .collect();
    shared.sort_unstable();
    shared.dedup();
    match shared[..] {
        [(_, play)] => Ok(play),
        [(fewest, play), (next, _), ..] if fewest < next => Ok(play),
        _ => Err("sound thread entry not clear".to_owned()),
    }
}

// The bundled sounds are a sorted table of (path, bytes) slices.
fn locate_sounds(image: &Image) -> Result<Vec<String>, String> {
    let word = size_of::<usize>();
    let path = |entry: usize| -> Option<String> {
        let (at, len) = (image.read_usize(entry)?, image.read_usize(entry + word)?);
        let text = std::str::from_utf8(image.read(at, len.min(64))?).ok()?;
        Some(text.strip_prefix("sounds/")?.strip_suffix(".mp3")?.to_owned())
    };
    for at in image.find(b".mp3") {
        let Some(start) = (1..64)
            .map(|back| at - back)
            .find(|&start| image.read(start, 7) == Some(&b"sounds/"[..]))
        else {
            continue;
        };
        let Some(mut entry) = image
            .pointer_refs(start)
            .into_iter()
            .find(|&entry| path(entry).is_some())
        else {
            continue;
        };
        while path(entry - 4 * word).is_some() {
            entry -= 4 * word;
        }
        let mut names = Vec::new();
        while let Some(name) = path(entry) {
            names.push(name);
            entry += 4 * word;
        }
        // A smaller table of 16 sound paths exists too.
        if names.len() >= MOST_SOUNDS_IN_OTHER_TABLES {
            return Ok(names);
        }
    }
    Err("bundled sound table not found".to_owned())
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
        select_guild: climb(image, GUILD_CLOSURE),
        route: climb(image, GUILD_CLOSURE).and_then(|select| locate_route(image, select)),
        join: climb(image, JOIN_CLOSURE),
        leave: climb(image, LEAVE_CLOSURE),
        // switch_to_voice_channel starts with the active session, which panics without one.
        // The Option it unwraps comes from its first call.
        session: climb(image, JOIN_CLOSURE)
            .and_then(|join| first_call(image, join))
            .and_then(|session| first_call(image, session)),
        status: locate_status(image),
        custom: locate_custom_status(image),
        sound: locate_sound(image),
        play: locate_sound(image).and_then(|sound| locate_play(image, sound)),
        sounds: locate_sounds(image),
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
        if let (Ok(select), Ok(_)) = (&found.select_guild, &found.route) {
            // SAFETY: the target starts select_guild_after and the detour forwards its arguments.
            let hooked = unsafe { Hook::install(*select, &SELECT_GUILD_TRAMPOLINE, select_guild_detour) };
            lines.push(match hooked {
                Ok(_) => format!("guild select hooked at {select:#x}"),
                Err(err) => format!("guild select hook failed: {err}"),
            });
        }
    }
    let results: [(&str, Result<usize, &String>); 17] = [
        ("update_entity", found.update.as_ref().copied()),
        ("show_channel", found.show.as_ref().copied()),
        ("open_channel_link", found.link.as_ref().copied()),
        ("open dm", found.dm.as_ref().copied()),
        ("toggle mute", found.mute.as_ref().copied()),
        ("toggle deafen", found.deafen.as_ref().copied()),
        ("clipboard write", found.copy.as_ref().map(|copy| copy.write)),
        ("open url", found.open.as_ref().copied()),
        ("select_guild_after", found.select_guild.as_ref().copied()),
        ("guild read", found.route.as_ref().map(|route| route.read)),
        ("join voice", found.join.as_ref().copied()),
        ("leave voice", found.leave.as_ref().copied()),
        ("session", found.session.as_ref().copied()),
        ("set_status", found.status.as_ref().copied()),
        ("set_custom_status", found.custom.as_ref().copied()),
        ("play_voice_sound", found.sound.as_ref().copied()),
        ("play sound bytes", found.play.as_ref().copied()),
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
    use crate::utils::pins::{Count, Offset, Pins};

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
        assert_eq!(
            call("setStatus", json!(["away", null])),
            "setStatus: argument 1 is not one of online, idle, dnd, invisible"
        );
        assert_eq!(
            call("setStatus", json!(["idle", -5])),
            "setStatus: argument 2 is not a positive number of milliseconds"
        );
        assert_eq!(
            call("setCustomStatus", json!(["hi", { "name": "blob" }, null])),
            "setCustomStatus: the emoji has no id"
        );
        assert_eq!(
            call("setCustomStatus", json!(["hi", null, "2h"])),
            "setCustomStatus: clearAfter is not one of today, 4h, 1h, 30m"
        );
        assert_eq!(
            call("joinVoiceChannel", json!([null])),
            "joinVoiceChannel: argument 1 is not a Discord id"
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
        let route = found.route.unwrap();
        pins.address("select_guild_after", found.select_guild.unwrap());
        pins.address("route_read", route.read);
        pins.pin("route_model_offset", Offset(route.model));
        pins.pin("route_guild_offset", Offset(route.guild));
        pins.address("join_voice", found.join.unwrap());
        pins.address("leave_voice", found.leave.unwrap());
        pins.address("session", found.session.unwrap());
        pins.address("set_status", found.status.unwrap());
        pins.address("set_custom_status", found.custom.unwrap());
        pins.address("play_voice_sound", found.sound.unwrap());
        pins.address("play_sound_bytes", found.play.unwrap());
        let sounds = found.sounds.unwrap();
        assert!(sounds.iter().any(|sound| sound == "message1"));
        pins.pin("sound_count", Count(sounds.len()));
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
            pins.address("select_guild_after", entry(found.select_guild));
            pins.address("join_voice", entry(found.join));
            pins.address("leave_voice", entry(found.leave));
            // Not located on Linux, where set_status does not call the status report itself.
            if variable == "EQUICORD_TEST_MACHO" {
                pins.address("set_status", entry(found.status));
            }
            pins.address("set_custom_status", entry(found.custom));
            pins.address("play_voice_sound", entry(found.sound));
            pins.address("play_sound_bytes", entry(found.play));
            let sounds = found.sounds.unwrap_or_else(|err| panic!("{variable}: {err}"));
            assert!(sounds.iter().any(|sound| sound == "message1"));
            pins.pin("sound_count", Count(sounds.len()));
        }
    }
}
