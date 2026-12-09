// Phoenix builds the rows of each context menu in one function per menu and returns them in a
// Vec. The message, user and channel menus hold mana rows, the server menu leyline rows. The
// hooks append the plugin rows once the builder returns. See docs/re/context-menus.md.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};
use serde_json::{json, Value};

use crate::api::context_menu::{self, Item, Menu};
use crate::components::gpui::{self, SharedString};
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::Image;
use crate::utils::sync::lock;
use crate::LogOnce;

const ID_PREFIX: &str = "equicord-menu-";
const SEPARATOR: u64 = 4;
const DANGER: u8 = 2;
const ROW_LIMIT: usize = 0x800;
const SHARED_STRING: usize = 0x18;
// A mana row that runs a closure: tag, a word Phoenix leaves 0, the Rc and its vtable, then the row.
const ACTION: u64 = 2;
const ACTION_RC: usize = 0x10;
const ACTION_ROW: usize = 0x20;
// The message the menu is for, as Phoenix keeps it. Read only once its two ids match the menu's.
const RECORD_AUTHOR: usize = 0x1d0;
const RECORD_CONTENT: usize = 0x1d8;
const RECORD_IDS: usize = 0x1e8;
const AUTHOR_ID: usize = 0x38;
const CONTENT_LIMIT: usize = 16 << 10;
// The user menu's place: pairs of a tag and a channel id, in the order Phoenix picks from them.
const USER_CHANNELS: [usize; 4] = [0x00, 0x20, 0x10, 0x40];
const REMEMBERED: usize = 16;

#[repr(C, align(16))]
struct Row([u8; ROW_LIMIT]);

#[repr(C)]
struct Callback {
    strong: usize,
    weak: usize,
    action: [usize; 3],
}

#[repr(C)]
struct CallbackVtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: unsafe extern "C" fn(*const [usize; 3], *const c_void, *mut c_void, *mut c_void),
    call_mut: unsafe extern "C" fn(*const [usize; 3], *const c_void, *mut c_void, *mut c_void),
    call: unsafe extern "C" fn(*const [usize; 3], *const c_void, *mut c_void, *mut c_void),
}

static CLICK: CallbackVtable = CallbackVtable {
    drop: 0,
    size: size_of::<[usize; 3]>(),
    align: align_of::<usize>(),
    call_once: on_click,
    call_mut: on_click,
    call: on_click,
};

#[derive(Debug, PartialEq)]
struct Mana {
    row_new: usize,
    push: usize,
    size: usize,
    danger: Option<usize>,
}

#[derive(Debug, PartialEq)]
struct Leyline {
    row_new: usize,
    push: usize,
    size: usize,
    danger: usize,
}

#[derive(Debug, PartialEq)]
struct MessageFields {
    record: usize,
    message: usize,
    channel: usize,
}

static MANA: OnceLock<Mana> = OnceLock::new();
static LEYLINE: OnceLock<Leyline> = OnceLock::new();
static MESSAGE_FIELDS: OnceLock<MessageFields> = OnceLock::new();
static CONTEXTS: Mutex<VecDeque<(usize, Value)>> = Mutex::new(VecDeque::new());
static UNREADABLE_MESSAGE: LogOnce = LogOnce::new();
static FAILED: LogOnce = LogOnce::new();

fn anchored(image: &Image, text: &[u8]) -> Result<(usize, usize), String> {
    let site = gpui::anchor(image, text)?;
    let (start, _) = image
        .function_bounds(site)
        .ok_or_else(|| format!("no function around {site:#x}"))?;
    Ok((start, site))
}

fn at_column(image: &Image, file: &[u8], col: u32) -> Result<usize, String> {
    match image.functions_at_column(file, col)[..] {
        [(start, _)] => Ok(start),
        ref found => Err(format!(
            "{}:{col} is in {} functions",
            String::from_utf8_lossy(file),
            found.len()
        )),
    }
}

fn outside_calls(image: &Image, function: usize) -> Vec<(usize, usize)> {
    let Some((start, end)) = image.function_bounds(function) else {
        return Vec::new();
    };
    code(image, start, end - start)
        .iter()
        .filter_map(|ins| Some((ins.ip() as usize, gpui::call_target(image, ins)?)))
        .filter(|(_, target)| !(start..end).contains(target))
        .collect()
}

fn code(image: &Image, start: usize, len: usize) -> Vec<Instruction> {
    image.instructions(start, len).unwrap_or_default()
}

// A Vec<T>::push indexes the buffer by the length times the size of T.
fn push_size(image: &Image, push: usize) -> Option<usize> {
    code(image, push, 0x60).iter().find_map(|ins| {
        (ins.mnemonic() == Mnemonic::Imul && ins.op_count() == 3)
            .then(|| ins.immediate(2) as usize)
            .filter(|size| (0x100..ROW_LIMIT).contains(size))
    })
}

fn byte_store(ins: &Instruction, value: Option<u8>) -> Option<usize> {
    let stored = match value {
        Some(value) => ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == value,
        None => ins.op1_kind() == OpKind::Register,
    };
    (ins.mnemonic() == Mnemonic::Mov
        && ins.op0_kind() == OpKind::Memory
        && ins.memory_size() == iced_x86::MemorySize::UInt8
        && ins.memory_base() != Register::RSP
        && ins.memory_base() != Register::RBP
        && stored)
        .then(|| ins.memory_displacement64() as usize)
}

fn mana(image: &Image, message: usize) -> Result<Mana, String> {
    let (start, site) = anchored(image, b"message-details")?;
    if start != message {
        return Err(format!("message-details is outside the message menu, at {site:#x}"));
    }
    let calls = outside_calls(image, message);
    let submenu = calls
        .iter()
        .rev()
        .find(|(at, _)| *at < site)
        .ok_or("no submenu row before message-details")?
        .1;
    let row_new = outside_calls(image, submenu)
        .first()
        .ok_or_else(|| format!("the submenu row at {submenu:#x} calls nothing"))?
        .1;
    let (push, size) = calls
        .iter()
        .filter(|(at, _)| *at > site)
        .take(4)
        .find_map(|&(_, target)| Some((target, push_size(image, target)?)))
        .ok_or("no row push after message-details")?;
    Ok(Mana {
        row_new,
        push,
        size,
        danger: mana_danger(image, size),
    })
}

// The red rows pass the danger color, 2, to a setter that stores it as one byte of the row.
fn mana_danger(image: &Image, size: usize) -> Option<usize> {
    let (start, site) = anchored(image, b"remove-emoji-reactions").ok()?;
    let color = gpui::abi(image).0[2];
    let (_, end) = image.function_bounds(start)?;
    let body = code(image, site, end - site);
    let setter = body.windows(3).find_map(|window| {
        let sets = window[..2].iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Register
                && ins.op0_register().full_register() == color
                && ins.op1_kind() == OpKind::Immediate8
                && ins.immediate8() == DANGER
        });
        (sets && window[2].mnemonic() == Mnemonic::Call)
            .then(|| gpui::call_target(image, &window[2]))
            .flatten()
    })?;
    let mut seen = vec![setter];
    seen.extend(
        outside_calls(image, setter)
            .into_iter()
            .map(|(_, target)| target)
            .take(1),
    );
    seen.into_iter().find_map(|function| {
        code(image, function, 0x60)
            .iter()
            .find_map(|ins| byte_store(ins, None).filter(|offset| (0x100..size).contains(offset)))
    })
}

fn leyline(image: &Image, guild: usize) -> Result<Leyline, String> {
    let (start, site) = anchored(image, b"[STAFF] Test Guild Report")?;
    if start != guild {
        return Err(format!("the staff report row is outside the server menu, at {site:#x}"));
    }
    let after: Vec<(usize, usize)> = outside_calls(image, guild)
        .into_iter()
        .filter(|(at, _)| *at > site)
        .collect();
    let &(call, row_new) = after.first().ok_or("no row after the staff report label")?;
    let danger = code(image, call, 0x40)
        .iter()
        .find_map(|ins| byte_store(ins, Some(DANGER)))
        .ok_or("the staff report row is not made red")?;
    let (push, size) = after[1..]
        .iter()
        .take(3)
        .find_map(|&(_, target)| Some((target, push_size(image, target)?)))
        .ok_or("no row push after the staff report row")?;
    if danger >= size {
        return Err(format!("the row color at {danger:#x} lies past the row size {size:#x}"));
    }
    Ok(Leyline {
        row_new,
        push,
        size,
        danger,
    })
}

// The message menu first clones the message it was opened on, then reads the message and channel ids.
fn message_fields(image: &Image, message: usize) -> Result<MessageFields, String> {
    let menu = gpui::abi(image).0[1];
    let body = code(image, message, 0x200);
    let at = body
        .iter()
        .position(|ins| ins.mnemonic() == Mnemonic::Lea && ins.memory_base() == menu && ins.memory_displacement64() > 0)
        .ok_or("the message menu never takes the address of its message")?;
    let record = body[at].memory_displacement64() as usize;
    let ids: Vec<usize> = body[at..]
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op1_kind() == OpKind::Memory
                && ins.memory_size() == iced_x86::MemorySize::UInt64
                && ins.memory_base() != Register::RSP
                && ins.memory_base() != Register::RBP
        })
        .map(|ins| ins.memory_displacement64() as usize)
        .filter(|offset| (record + 8..0x100).contains(offset))
        .take(2)
        .collect();
    let [message, channel] = ids[..] else {
        return Err(format!("the message menu reads {} ids after the message", ids.len()));
    };
    Ok(MessageFields {
        record,
        message,
        channel,
    })
}

fn guild_click(image: &Image) -> Result<usize, String> {
    let select = at_column(image, b"discord-desktop-channel-list-view/src/guild_menu.rs", 47)?;
    match image.callers(select)[..] {
        [site] => image
            .function_start(site)
            .ok_or_else(|| format!("no function around {site:#x}")),
        ref found => Err(format!(
            "the server menu choice at {select:#x} has {} callers",
            found.len()
        )),
    }
}

struct Targets {
    message: Result<usize, String>,
    user: Result<usize, String>,
    channel: Result<usize, String>,
    guild: Result<usize, String>,
    guild_click: Result<usize, String>,
}

fn targets(image: &Image) -> Targets {
    Targets {
        message: anchored(image, b"message_context_menu").map(|(start, _)| start),
        user: anchored(image, b"guild channel user menu").map(|(start, _)| start),
        channel: at_column(image, b"discord-desktop-channel-list/src/channel_menu.rs", 84),
        guild: anchored(image, b"[STAFF] Test Guild Report").map(|(start, _)| start),
        guild_click: guild_click(image),
    }
}

/// # Safety
///
/// `at` holds a readable `T`.
unsafe fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the caller's promise.
    unsafe { (at as *const T).read_unaligned() }
}

fn id(value: u64) -> Option<String> {
    (value >> 22 != 0).then(|| value.to_string())
}

fn remember(context: Value) -> usize {
    let mut contexts = lock(&CONTEXTS);
    if let Some((serial, last)) = contexts.back() {
        if *last == context {
            return *serial;
        }
    }
    let serial = contexts.back().map_or(1, |(serial, _)| serial + 1);
    contexts.push_back((serial, context));
    if contexts.len() > REMEMBERED {
        contexts.pop_front();
    }
    serial
}

unsafe extern "C" fn on_click(action: *const [usize; 3], _: *const c_void, _: *mut c_void, _: *mut c_void) {
    // SAFETY: our Rc holds the words append_mana wrote.
    let [item, serial, _] = unsafe { *action };
    let _ = catch_unwind(|| {
        let context = lock(&CONTEXTS)
            .iter()
            .find(|(known, _)| *known == serial)
            .map(|(_, context)| context.clone());
        if let Some(context) = context {
            context_menu::clicked(item as u32, context);
        }
    });
}

unsafe fn rc_closure(allocate: usize, item: u32, serial: usize) -> *mut Callback {
    // SAFETY: Phoenix's allocator takes an alignment and a size, and Phoenix frees the Rc with it.
    unsafe {
        let allocate: extern "C" fn(usize, usize) -> *mut Callback = std::mem::transmute(allocate);
        let rc = allocate(align_of::<Callback>(), size_of::<Callback>());
        rc.write(Callback {
            strong: 1,
            weak: 1,
            action: [item as usize, serial, 0],
        });
        rc
    }
}

/// # Safety
///
/// `rows` is the Vec of mana rows the builder just returned.
unsafe fn append_mana(rows: usize, items: &[Item], context: Value) {
    let (Some(mana), Some(allocate)) = (MANA.get(), gpui::allocator()) else {
        return;
    };
    let serial = remember(context);
    // SAFETY: the located row constructor and push take these arguments, see mana().
    unsafe {
        let row_new: extern "C" fn(*mut u8, *const SharedString, u32, u32) = std::mem::transmute(mana.row_new);
        let push: extern "C" fn(usize, *const u8) = std::mem::transmute(mana.push);
        let mut row = Row([0; ROW_LIMIT]);
        row.0[..8].copy_from_slice(&SEPARATOR.to_le_bytes());
        push(rows, row.0.as_ptr());
        for item in items {
            let label = SharedString::new(item.label);
            let mut inner = Row([0; ROW_LIMIT]);
            row_new(inner.0.as_mut_ptr(), &label, 0, 0);
            let mut row = Row([0; ROW_LIMIT]);
            row.0[..8].copy_from_slice(&ACTION.to_le_bytes());
            let rc = rc_closure(allocate, item.id, serial);
            row.0[ACTION_RC..ACTION_RC + 8].copy_from_slice(&(rc as usize).to_le_bytes());
            row.0[ACTION_RC + 8..ACTION_ROW].copy_from_slice(&(&raw const CLICK as usize).to_le_bytes());
            row.0[ACTION_ROW..mana.size].copy_from_slice(&inner.0[..mana.size - ACTION_ROW]);
            if let (true, Some(danger)) = (item.danger, mana.danger) {
                row.0[ACTION_ROW + danger] = DANGER;
            }
            push(rows, row.0.as_ptr());
        }
    }
}

/// # Safety
///
/// `rows` is the Vec of leyline rows the server menu builder just returned.
unsafe fn append_leyline(rows: usize, items: &[Item]) {
    let Some(leyline) = LEYLINE.get() else {
        return;
    };
    // SAFETY: the located row constructor and push take these arguments, see leyline().
    unsafe {
        let row_new: extern "C" fn(*mut u8, *const u8, usize, *const u8, usize) = std::mem::transmute(leyline.row_new);
        let push: extern "C" fn(usize, *const u8) = std::mem::transmute(leyline.push);
        let mut row = Row([0; ROW_LIMIT]);
        row.0[..8].copy_from_slice(&SEPARATOR.to_le_bytes());
        push(rows, row.0.as_ptr());
        for item in items {
            let id = format!("{ID_PREFIX}{}", item.id);
            let mut row = Row([0; ROW_LIMIT]);
            row_new(
                row.0.as_mut_ptr(),
                id.as_ptr(),
                id.len(),
                item.label.as_ptr(),
                item.label.len(),
            );
            if item.danger {
                row.0[leyline.danger] = DANGER;
            }
            push(rows, row.0.as_ptr());
        }
    }
}

/// # Safety
///
/// `at` holds a SharedString.
unsafe fn shared_string(at: usize) -> Option<String> {
    // SAFETY: the caller's promise, and each variant keeps its text where its tag says.
    unsafe {
        let tag: u8 = read(at);
        let (text, len) = match tag {
            0..0x18 => (at + 1, usize::from(tag)),
            0x18 => (read(at + 8), read(at + 16)),
            0x19 => (read::<usize>(at + 8) + 0x10, read(at + 16)),
            _ => return None,
        };
        if len > 64 {
            return None;
        }
        String::from_utf8(std::slice::from_raw_parts(text as *const u8, len).to_vec()).ok()
    }
}

/// # Safety
///
/// `menu` is the message builder's second argument, the menu it is building.
unsafe fn message_context(menu: usize) -> Value {
    let Some(fields) = MESSAGE_FIELDS.get() else {
        return Value::Null;
    };
    // SAFETY: the offsets were read from the builder, and the record is read only once its ids match.
    unsafe {
        let message: u64 = read(menu + fields.message);
        let channel: u64 = read(menu + fields.channel);
        let mut context = json!({ "messageId": id(message), "channelId": id(channel) });
        let record: usize = read(menu + fields.record);
        if record == 0 || read::<[u64; 2]>(record + RECORD_IDS) != [message, channel] {
            UNREADABLE_MESSAGE.log(|| {
                "context menus: the message record does not hold the menu's ids, so rows get no author or content"
                    .to_owned()
            });
            return context;
        }
        let author: usize = read(record + RECORD_AUTHOR);
        if author != 0 {
            context["authorId"] = Value::from(id(read(author + AUTHOR_ID)));
        }
        let (text, len): (usize, usize) = (read(record + RECORD_CONTENT), read(record + RECORD_CONTENT + 8));
        if text != 0 && len <= CONTENT_LIMIT {
            let bytes = std::slice::from_raw_parts((text + 0x10) as *const u8, len);
            context["content"] = Value::from(String::from_utf8_lossy(bytes));
        }
        context
    }
}

/// # Safety
///
/// `place` is the user builder's fifth argument.
unsafe fn user_context(user: u64, guild: (u64, u64), place: usize) -> Value {
    let channel = USER_CHANNELS.iter().find_map(|&pair| {
        // SAFETY: the caller's promise, the struct is longer than its last pair.
        let [tag, channel]: [u64; 2] = unsafe { read(place + pair) };
        (tag == 1).then_some(channel)
    });
    json!({
        "userId": id(user),
        "guildId": (guild.0 == 1).then(|| id(guild.1)).flatten(),
        "channelId": channel.and_then(id),
    })
}

fn guarded(run: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(run)).is_err() {
        FAILED.log(|| "context menus: adding plugin rows panicked, the menu shows Phoenix's rows only".to_owned());
    }
}

type Message = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type User = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize) -> usize;
type Channel = extern "C-unwind" fn(usize, usize, usize, usize) -> usize;
type Guild = extern "C-unwind" fn(usize, usize, usize, usize, usize) -> usize;
type Click = extern "C-unwind" fn(usize, usize, usize, usize) -> usize;

static MESSAGE: Trampoline<Message> = Trampoline::new();
static USER: Trampoline<User> = Trampoline::new();
static CHANNEL: Trampoline<Channel> = Trampoline::new();
static GUILD: Trampoline<Guild> = Trampoline::new();
static GUILD_CLICK: Trampoline<Click> = Trampoline::new();

extern "C-unwind" fn on_message(
    rows: usize,
    menu: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> usize {
    let items = context_menu::items(Menu::Message);
    let context = (!items.is_empty())
        .then(|| {
            catch_unwind(|| {
                // SAFETY: Phoenix called the builder with its menu.
                unsafe { message_context(menu) }
            })
            .ok()
        })
        .flatten();
    // SAFETY: set before the entry is patched.
    let out = unsafe { MESSAGE.original() }(rows, menu, a, b, c, d, e, f);
    if let Some(context) = context {
        // SAFETY: the builder returned its rows in `rows`.
        guarded(|| unsafe { append_mana(rows, &items, context) });
    }
    out
}

extern "C-unwind" fn on_user(
    rows: usize,
    user: usize,
    tag: usize,
    guild: usize,
    place: usize,
    a: usize,
    b: usize,
) -> usize {
    let items = context_menu::items(Menu::User);
    let context = (!items.is_empty())
        .then(|| {
            catch_unwind(|| {
                // SAFETY: Phoenix called the builder with its place.
                unsafe { user_context(user as u64, (tag as u64, guild as u64), place) }
            })
            .ok()
        })
        .flatten();
    // SAFETY: set before the entry is patched.
    let out = unsafe { USER.original() }(rows, user, tag, guild, place, a, b);
    if let Some(context) = context {
        // SAFETY: the builder returned its rows in `rows`.
        guarded(|| unsafe { append_mana(rows, &items, context) });
    }
    out
}

extern "C-unwind" fn on_channel(rows: usize, channel: usize, a: usize, b: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let out = unsafe { CHANNEL.original() }(rows, channel, a, b);
    let items = context_menu::items(Menu::Channel);
    if !items.is_empty() {
        // SAFETY: the builder returned its rows in `rows`.
        guarded(|| unsafe { append_mana(rows, &items, json!({ "channelId": id(channel as u64) })) });
    }
    out
}

extern "C-unwind" fn on_guild(rows: usize, a: usize, b: usize, c: usize, d: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let out = unsafe { GUILD.original() }(rows, a, b, c, d);
    let items = context_menu::items(Menu::Guild);
    if !items.is_empty() {
        // SAFETY: the builder returned its rows in `rows`.
        guarded(|| unsafe { append_leyline(rows, &items) });
    }
    out
}

// A server menu row's click closure holds the row's id and the server's id.
extern "C-unwind" fn on_guild_click(closure: usize, a: usize, b: usize, c: usize) -> usize {
    let ours = catch_unwind(|| {
        // SAFETY: the closure data is the row id and then the server id.
        let (id, guild) = unsafe { (shared_string(closure)?, read::<u64>(closure + SHARED_STRING)) };
        Some((id.strip_prefix(ID_PREFIX)?.parse::<u32>().ok()?, guild))
    });
    if let Ok(Some((item, guild))) = ours {
        let _ = catch_unwind(|| context_menu::clicked(item, json!({ "guildId": id(guild) })));
        return 0;
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { GUILD_CLICK.original() };
    original(closure, a, b, c)
}

fn hook<F: crate::utils::hook::HookFn>(
    image: &Image,
    found: &Result<usize, String>,
    arguments: usize,
    slot: &Trampoline<F>,
    detour: F,
) -> Result<usize, String> {
    let target = found.clone()?;
    arguments::forwards(image, target, arguments).map_err(|refusal| refusal.describe("the builder"))?;
    // SAFETY: target starts the function the anchor names, and the detour forwards every argument it reads.
    unsafe { Hook::install(target, slot, detour) }.map(|_| target)
}

fn status(name: &str, result: Result<usize, String>) -> String {
    match result {
        Ok(at) => format!("{name} hooked at {at:#x}"),
        Err(err) => format!("{name} off: {err}"),
    }
}

pub fn install(image: &Image) -> String {
    let targets = targets(image);
    let mana = targets
        .message
        .clone()
        .and_then(|message| mana(image, message))
        .map(|found| {
            let _ = MANA.set(found);
        });
    let leyline = targets
        .guild
        .clone()
        .and_then(|guild| leyline(image, guild))
        .map(|found| {
            let _ = LEYLINE.set(found);
        });
    let fields = targets
        .message
        .clone()
        .and_then(|message| message_fields(image, message))
        .map(|found| {
            let _ = MESSAGE_FIELDS.set(found);
        });
    let message = mana
        .clone()
        .and(fields.clone())
        .and_then(|()| hook(image, &targets.message, 8, &MESSAGE, on_message));
    let user = mana
        .clone()
        .and_then(|()| hook(image, &targets.user, 7, &USER, on_user));
    let channel = mana.and_then(|()| hook(image, &targets.channel, 4, &CHANNEL, on_channel));
    let guild = leyline
        .and_then(|()| hook(image, &targets.guild_click, 4, &GUILD_CLICK, on_guild_click))
        .and_then(|_| hook(image, &targets.guild, 5, &GUILD, on_guild));
    let danger = match MANA.get().and_then(|mana| mana.danger) {
        Some(_) => String::new(),
        None => ", red rows off in mana menus".to_owned(),
    };
    format!(
        "context menus: {}, {}, {}, {}{danger}",
        status("message", message),
        status("user", user),
        status("channel", channel),
        status("server", guild),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Offset, Pins, Size};

    #[test]
    fn locates_the_menu_builders() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let targets = targets(&image);
            let mut pins = Pins::open(&image, "context_menus.builders");
            for (name, found) in [
                ("message", &targets.message),
                ("user", &targets.user),
                ("channel", &targets.channel),
                ("guild", &targets.guild),
                ("guild_click", &targets.guild_click),
            ] {
                let at = found.clone().unwrap_or_else(|err| panic!("{variable}: {name}: {err}"));
                pins.address(name, at);
            }
        }
    }

    #[test]
    fn locates_the_row_builders_and_fields() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let targets = targets(&image);
            let message = targets.message.unwrap();
            let mana = mana(&image, message).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let leyline = leyline(&image, targets.guild.unwrap()).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let fields = message_fields(&image, message).unwrap_or_else(|err| panic!("{variable}: {err}"));
            assert!(
                fields.record < fields.message && fields.record < fields.channel,
                "{variable}"
            );
            let mut pins = Pins::open(&image, "context_menus.rows");
            pins.address("mana_row_new", mana.row_new);
            pins.address("mana_push", mana.push);
            pins.pin("mana_row_size", Size(mana.size));
            pins.pin("mana_danger_offset", mana.danger.map(Offset));
            pins.address("leyline_row_new", leyline.row_new);
            pins.address("leyline_push", leyline.push);
            pins.pin("leyline_row_size", Size(leyline.size));
            pins.pin("leyline_danger_offset", Offset(leyline.danger));
            pins.pin("message_record_offset", Offset(fields.record));
            pins.pin("message_id_offset", Offset(fields.message));
            pins.pin("message_channel_offset", Offset(fields.channel));
        }
    }

    #[test]
    fn the_hooked_builders_read_the_arguments_their_detours_forward() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let targets = targets(&image);
        for (found, forwarded) in [
            (targets.message, 8),
            (targets.user, 7),
            (targets.channel, 4),
            (targets.guild, 5),
            (targets.guild_click, 4),
        ] {
            let target = found.unwrap();
            assert_eq!(arguments::forwards(&image, target, forwarded), Ok(()), "{target:#x}");
        }
    }

    #[test]
    fn a_context_seen_again_keeps_its_serial_and_old_ones_are_forgotten() {
        let first = remember(json!({ "channelId": "1" }));
        assert_eq!(remember(json!({ "channelId": "1" })), first);
        let second = remember(json!({ "channelId": "2" }));
        assert_eq!(second, first + 1);
        for n in 0..REMEMBERED {
            remember(json!({ "channelId": n.to_string(), "n": n }));
        }
        assert!(!lock(&CONTEXTS).iter().any(|(serial, _)| *serial == first));
    }

    #[test]
    fn shared_strings_are_read_inline_and_borrowed() {
        let mut inline = [0u8; SHARED_STRING];
        inline[0] = 3;
        inline[1..4].copy_from_slice(b"abc");
        // SAFETY: each of these is a SharedString.
        let read = |at: usize| unsafe { shared_string(at) };
        assert_eq!(read(inline.as_ptr() as usize).as_deref(), Some("abc"));
        let text = "equicord-menu-12345678901";
        let borrowed = SharedString::new(text);
        assert_eq!(read(&raw const borrowed as usize).as_deref(), Some(text));
        assert_eq!(read([0xffu8; SHARED_STRING].as_ptr() as usize), None);
    }
}
