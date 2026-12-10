use core::ffi::c_void;
use core::mem::transmute;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use discord_types::shared::ids::UserId;
use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};

use super::locate::{abi, branch_target, call_target, mov_imm32};
use super::{
    anchor, direct_calls, keep, Callback, CallbackVtable, Div, Gpui, SharedString, Size, StrAction, Variant, BASICS,
    CONTROLS,
};
use crate::utils::arguments::{self, Abi, Holding};
use crate::utils::image::{choose, unique, Image, Survivors};
use crate::utils::sync::lock;

#[derive(Clone, Copy, Debug, PartialEq)]
struct EntityLookup {
    function: usize,
    entities: usize,
}

const ENTITY_MAP_MAX: usize = 0x1000;

#[derive(Clone, Copy, Debug, PartialEq)]
struct EntityRead {
    read: usize,
    workspace: usize,
    lookup: EntityLookup,
}

struct Modals {
    settings: usize,
    entity: Result<EntityRead, String>,
    update: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Confirm {
    Labels { cancel: usize, variant: usize },
    Records { cancel_drop: usize },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct AppApi(usize);

struct ConfirmModal {
    api: AppApi,
    slot: usize,
    builder: usize,
    layout: Confirm,
}

#[repr(C)]
struct IntlRecord {
    key: *const u8,
    key_len: usize,
    text: *const u8,
    text_len: usize,
    hash: u64,
}

impl IntlRecord {
    const fn new(key: &'static str, text: &'static str) -> IntlRecord {
        let (bytes, mut hash, mut at) = (key.as_bytes(), 0xcbf2_9ce4_8422_2325u64, 0);
        while at < bytes.len() {
            hash = (hash ^ bytes[at] as u64).wrapping_mul(0x0100_0000_01b3);
            at += 1;
        }
        IntlRecord {
            key: key.as_ptr(),
            key_len: key.len(),
            text: text.as_ptr(),
            text_len: text.len(),
            hash,
        }
    }
}

const CONFIRM_RECORDS_BODY: usize = 0xf0;

// A view modal: our own AnyView whose render fn wraps our Div in Phoenix's Modal.
// See docs/re/view-modal.md.
struct Views {
    api: AppApi,
    open: usize,
    close: usize,
    upgrade: usize,
    modal_new: usize,
    modal_child: usize,
    modal_any: usize,
    on_close: usize,
}

#[repr(C, align(16))]
struct ModalBuffer([u8; 0x400]);

// Mana's sm, md and lg modal sizes. Unset, Phoenix picks sm or md.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModalSize {
    Small = 0,
    Medium = 1,
    Large = 2,
}

pub type Content = fn(&Gpui, &'static str) -> Div;

static MODALS: OnceLock<Modals> = OnceLock::new();
static CONFIRM: OnceLock<ConfirmModal> = OnceLock::new();
static VIEWS: OnceLock<Views> = OnceLock::new();
static SIZE_FIELD: OnceLock<usize> = OnceLock::new();
// Mana Button tooltip text (Option<SharedString>) and position (Option<u8>) offsets.
static TOOLTIP: OnceLock<Tooltip> = OnceLock::new();
struct Tooltip {
    text: usize,
    position: usize,
}
// Phoenix's account window scope key fn: {app, entity id} -> (u64, u64) in rax:rdx.
static SCOPE: OnceLock<usize> = OnceLock::new();
// The profile card's View Full Profile: the app API slot that opens a user's full
// profile, the builder of its context argument and the context's "not from a popout"
// flag, and the wrapper Phoenix calls the slot through. See docs/re/user-profile.md.
#[derive(PartialEq)]
struct Profile {
    api: AppApi,
    slot: usize,
    context: usize,
    flag: usize,
    wrapper: usize,
    image: (usize, usize),
}
static PROFILE: OnceLock<Profile> = OnceLock::new();
// Drop of the Option<AnyView> the slot returns, looked up on first use.
static PROFILE_DROP: OnceLock<Option<usize>> = OnceLock::new();
static PROFILE_OPEN_CALLBACK: CallbackVtable = CallbackVtable::new(on_profile_workspace as *const c_void);
// Phoenix's own avatar path: user store lookup, CDN URL, image pipeline and the
// Mana Avatar component. See docs/re/avatars.md.
struct Avatars {
    session: usize,
    url: usize,
    image: usize,
    image_flag: usize,
    new: usize,
    source: usize,
    into_any: usize,
    size: usize,
}
static AVATARS: OnceLock<Avatars> = OnceLock::new();
#[derive(Clone, Copy)]
enum AvatarOutcome {
    Unprepared,
    NoScope,
    OutsideRender,
    NoSession,
    NotCached,
    Built,
}
impl AvatarOutcome {
    fn describe(self) -> &'static str {
        match self {
            AvatarOutcome::Unprepared => "refused, the avatar calls were not found",
            AvatarOutcome::NoScope => "refused, the account scope was not found",
            AvatarOutcome::OutsideRender => "refused, no app or workspace while rendering",
            AvatarOutcome::NoSession => "refused, no session for the workspace account",
            AvatarOutcome::NotCached => "refused, the user is not cached and has no member entry",
            AvatarOutcome::Built => "built from the user store",
        }
    }
}
static AVATAR_OUTCOMES: AtomicU8 = AtomicU8::new(0);
// The EntityId of the view our modal last rendered in, for redraw_view.
static MODAL_VIEW: AtomicU64 = AtomicU64::new(0);
static MODAL_OPEN: AtomicBool = AtomicBool::new(false);
// Mana's text input: a FieldState entity that owns the text and a TextInput element
// built from it on every render. See docs/re/text-input.md.
struct Inputs {
    lookup: EntityLookup,
    field_new: usize,
    field_value: usize,
    value_at: usize,
    field_size: usize,
    input_new: usize,
    input_child: usize,
}
static INPUTS: OnceLock<Inputs> = OnceLock::new();
static PLACEHOLDER: OnceLock<usize> = OnceLock::new();
// The strong FieldState handle is never dropped, so the entity keeps its text and focus.
struct Field {
    handle: [u8; 0x20],
    text: String,
    value: Option<String>,
}
static FIELDS: Mutex<BTreeMap<&'static str, Field>> = Mutex::new(BTreeMap::new());
#[repr(C, align(16))]
struct InputBuffer([u8; 0x400]);
#[repr(C, align(16))]
struct AvatarBuffer([u8; 0x200]);
// The app and window while our modal renders, for content that reads Phoenix state.
static RENDER_APP: AtomicUsize = AtomicUsize::new(0);
pub(super) static RENDER_WINDOW: AtomicUsize = AtomicUsize::new(0);
static WORKSPACE: AtomicU64 = AtomicU64::new(0);
// Byte copy of the settings view's api Workspace handle, refreshed on every settings render.
static WEAK: Mutex<[u8; 0x20]> = Mutex::new([0; 0x20]);
static SHOWN: Mutex<Option<(&'static str, Content)>> = Mutex::new(None);
const WORKSPACE_TYPE: &str = "discord_desktop_app_api::workspace::Workspace";
#[cfg(windows)]
pub type Panel = fn(&Gpui) -> (&'static str, ModalSize, Div);
#[cfg(windows)]
static PANEL: OnceLock<(Panel, fn())> = OnceLock::new();
#[cfg(windows)]
static PANEL_VIEW: AtomicU64 = AtomicU64::new(0);
#[cfg(windows)]
static PANEL_OPEN: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
const DESKTOP_WORKSPACE_TYPE: &str = "discord_desktop_workspace::workspace::Workspace";

static INFO_CALLBACK: CallbackVtable = CallbackVtable::new(on_info as *const c_void);
static CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_close as *const c_void);
static OPEN_CALLBACK: CallbackVtable = CallbackVtable::new(on_workspace as *const c_void);
static VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_view as *const c_void);
static OPEN_VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_open_view as *const c_void);
static VIEW_CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_view_close as *const c_void);
static CLOSE_VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_close_view as *const c_void);
static PROFILE_CALLBACK: CallbackVtable = CallbackVtable::new(on_profile as *const c_void);
#[cfg(windows)]
static PANEL_CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_panel_close as *const c_void);

unsafe extern "C" fn on_info(action: *const StrAction, _event: *const c_void, _window: *mut c_void, app: *mut c_void) {
    // SAFETY: our GPUI closure captures a content handler and the name it is called with, written by StrAction::words.
    let (content, name) = unsafe {
        let content: fn(&'static str) -> (&'static str, &'static str) = transmute((*action).call);
        (content, (*action).arg())
    };
    let (title, message) = content(name);
    let (Some(modals), id) = (MODALS.get(), WORKSPACE.load(Ordering::Relaxed)) else {
        return;
    };
    if id == 0 {
        return;
    }
    let mut strings = [title, message];
    let name = "discord_desktop_app_api::workspace::Workspace";
    // SAFETY: update_entity leases the workspace and calls our closure with it and the app.
    unsafe {
        let update: extern "C" fn(*mut c_void, *const u64, *const u8, usize, *mut &'static str, *const CallbackVtable) =
            transmute(modals.update);
        update(
            app,
            &id,
            name.as_ptr(),
            name.len(),
            strings.as_mut_ptr(),
            &OPEN_CALLBACK,
        );
    }
}

unsafe extern "C" fn on_workspace(
    strings: *const [&'static str; 2],
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let Some(confirm) = CONFIRM.get() else {
        return;
    };
    let mut body = [0u8; 0x100];
    let mut close = [0usize; 2];
    // SAFETY: the confirm body builder and the app API slot take these buffers and the leased workspace.
    unsafe {
        let [title, message] = *strings;
        match confirm.layout {
            Confirm::Labels { cancel, variant } => {
                let builder: extern "C" fn(*mut u8, *const SharedString, *const SharedString, *const SharedString) =
                    transmute(confirm.builder);
                builder(
                    body.as_mut_ptr(),
                    &SharedString::new(title),
                    &SharedString::new(message),
                    &SharedString::new("Close"),
                );
                body[cancel] = 0xff;
                body[variant] = 0;
            }
            Confirm::Records { cancel_drop } => {
                let records = [
                    IntlRecord::new("EQUICORD_INFO_TITLE", title),
                    IntlRecord::new("EQUICORD_INFO_BODY", message),
                    IntlRecord::new("EQUICORD_INFO_CLOSE", "Close"),
                ];
                let builder: extern "C" fn(*mut u8, *const IntlRecord, *const IntlRecord, *const IntlRecord) =
                    transmute(confirm.builder);
                builder(body.as_mut_ptr(), &records[0], &records[1], &records[2]);
                let drop: extern "C" fn(*mut u8) = transmute(cancel_drop);
                drop(body.as_mut_ptr());
                info_records(&mut body);
            }
        }
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(confirm.api.0);
        let table = api(app);
        if table.is_null() {
            return;
        }
        let open: extern "C" fn(*mut c_void, *const u8, *mut Callback, *const CallbackVtable, *mut c_void) =
            transmute(table.add(confirm.slot).cast::<usize>().read());
        Gpui.callback(close.as_mut_ptr().cast(), [0; 3], &CLOSE_CALLBACK);
        open(
            workspace,
            body.as_ptr(),
            close[0] as *mut Callback,
            &CLOSE_CALLBACK,
            app,
        );
    }
}

pub struct Ask {
    pub title: &'static str,
    pub message: &'static str,
    pub confirm: &'static str,
    pub action: fn(),
}

static ASK_CALLBACK: CallbackVtable = CallbackVtable::new(on_ask as *const c_void);
static ASK_OPEN_CALLBACK: CallbackVtable = CallbackVtable::new(on_ask_workspace as *const c_void);
static ASKED_CALLBACK: CallbackVtable = CallbackVtable::new(on_asked as *const c_void);

unsafe extern "C" fn on_ask(action: *const usize, _event: *const c_void, _window: *mut c_void, app: *mut c_void) {
    // SAFETY: our GPUI closure captures a &'static Ask.
    update_workspace(app, unsafe { *action } as *mut c_void, &ASK_OPEN_CALLBACK);
}

// The confirm modal's body keeps the builder's Cancel and red confirm button.
unsafe extern "C" fn on_ask_workspace(
    ask: *const Ask,
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let Some(confirm) = CONFIRM.get() else {
        return;
    };
    let mut body = [0u8; 0x100];
    let mut confirmed = [0usize; 2];
    // SAFETY: the confirm body builder and the app API slot take these buffers and the leased workspace.
    unsafe {
        let ask = &*ask;
        match confirm.layout {
            Confirm::Labels { .. } => {
                let builder: extern "C" fn(*mut u8, *const SharedString, *const SharedString, *const SharedString) =
                    transmute(confirm.builder);
                builder(
                    body.as_mut_ptr(),
                    &SharedString::new(ask.title),
                    &SharedString::new(ask.message),
                    &SharedString::new(ask.confirm),
                );
            }
            Confirm::Records { .. } => {
                let records = [
                    IntlRecord::new("EQUICORD_CONFIRM_TITLE", ask.title),
                    IntlRecord::new("EQUICORD_CONFIRM_BODY", ask.message),
                    IntlRecord::new("EQUICORD_CONFIRM_ACTION", ask.confirm),
                ];
                let builder: extern "C" fn(*mut u8, *const IntlRecord, *const IntlRecord, *const IntlRecord) =
                    transmute(confirm.builder);
                builder(body.as_mut_ptr(), &records[0], &records[1], &records[2]);
            }
        }
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(confirm.api.0);
        let table = api(app);
        if table.is_null() {
            return;
        }
        let open: extern "C" fn(*mut c_void, *const u8, *mut Callback, *const CallbackVtable, *mut c_void) =
            transmute(table.add(confirm.slot).cast::<usize>().read());
        let action = [ask.action as usize, 0, 0];
        Gpui.callback(confirmed.as_mut_ptr().cast(), action, &ASKED_CALLBACK);
        open(
            workspace,
            body.as_ptr(),
            confirmed[0] as *mut Callback,
            &ASKED_CALLBACK,
            app,
        );
    }
}

unsafe extern "C" fn on_asked(action: *const usize, _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: our confirm callback captures one function pointer of this type.
    let action: fn() = unsafe { transmute(*action) };
    action();
}

fn info_records(body: &mut [u8; 0x100]) {
    body[..8].fill(0);
    body[CONFIRM_RECORDS_BODY - 8] = 0;
}

unsafe extern "C" fn on_close(_action: *const usize, _window: *mut c_void, _app: *mut c_void) {}

extern "C" {
    fn eq_call_pair(arg: *const [u64; 2], target: usize, out: *mut [u64; 2]);
}

// Calls a one argument function that returns a pair in rax:rdx.
#[cfg(windows)]
core::arch::global_asm!(
    ".globl eq_call_pair",
    ".p2align 4",
    "eq_call_pair:",
    "    push rbx",
    "    sub rsp, 0x20",
    "    mov rbx, r8",
    "    call rdx",
    "    mov [rbx], rax",
    "    mov [rbx + 8], rdx",
    "    add rsp, 0x20",
    "    pop rbx",
    "    ret",
);
#[cfg(not(windows))]
core::arch::global_asm!(
    ".globl eq_call_pair",
    ".p2align 4",
    "eq_call_pair:",
    "    push rbx",
    "    mov rbx, rdx",
    "    call rsi",
    "    mov [rbx], rax",
    "    mov [rbx + 8], rdx",
    "    pop rbx",
    "    ret",
);

unsafe extern "C" fn on_profile(action: *const usize, _event: *const c_void, window: *mut c_void, app: *mut c_void) {
    let mut data = [unsafe { *action }, window as usize];
    update_workspace(app, data.as_mut_ptr().cast(), &PROFILE_OPEN_CALLBACK);
}

unsafe extern "C" fn on_profile_workspace(
    data: *mut [usize; 2],
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    #[repr(C, align(16))]
    struct Buffer([u8; 0x100]);
    let Some(profile) = PROFILE.get() else { return };
    let Some(open) = api_slot(app, profile.api, profile.slot) else {
        return;
    };
    let [user, window] = unsafe { *data };
    let (mut context, mut view) = (Buffer([0; 0x100]), Buffer([0; 0x100]));
    // SAFETY: what the profile card's View Full Profile does: an empty context, then
    // the slot in mode 0, which opens the profile and returns its view to drop.
    unsafe {
        let build: extern "C" fn(*mut u8, u8, *const u8) = transmute(profile.context);
        build(context.0.as_mut_ptr(), 0, std::ptr::null());
        context.0[profile.flag] = 1;
        let open: extern "C" fn(*mut u8, *mut c_void, *const u8, u64, u64, u64, u8, *mut c_void, *mut c_void) =
            transmute(open);
        open(
            view.0.as_mut_ptr(),
            workspace,
            context.0.as_ptr(),
            user as u64,
            0,
            0,
            0,
            window as *mut c_void,
            app,
        );
        if view.0.as_ptr().cast::<u32>().read_unaligned() == 0 {
            return;
        }
        if let Some(drop) = *PROFILE_DROP.get_or_init(|| profile_drop(profile)) {
            let drop: extern "C" fn(*mut u8) = transmute(drop);
            drop(view.0.as_mut_ptr());
        }
    }
}

// Phoenix drops the returned view right after its calls to the wrapper. Only run on
// first use, since it scans all code for those calls.
fn profile_drop(profile: &Profile) -> Option<usize> {
    let image = Image::loaded(profile.image.0, profile.image.1);
    let (args, _) = abi(&image);
    // Other callers pass the view on instead; the drop is the call whose first argument
    // `lea` names the same stack slot the wrapper returned into.
    let mut drops: Vec<usize> = image
        .callers(profile.wrapper)
        .into_iter()
        .filter_map(|at| {
            let instructions = code_from(&image, image.function_start(at)?, at + 0x40)?;
            let call = instructions.iter().position(|ins| ins.ip() as usize == at)?;
            let slot = |ins: &Instruction| {
                (ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == args[0])
                    .then(|| (ins.memory_base(), ins.memory_displacement64()))
            };
            let sret = instructions[..call].iter().rev().find_map(slot)?;
            let after = &instructions[call + 1..];
            let next = after.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
            if next == 0
                || slot(&after[next - 1]) != Some(sret)
                || after[..next].iter().any(Instruction::is_jcc_short_or_near)
            {
                return None;
            }
            direct_calls(&image, after[next].ip() as usize, after[next].len(), false)
                .ok()?
                .first()
                .copied()
        })
        .collect();
    drops.dedup();
    let [drop] = drops[..] else {
        crate::log("settings: profile view drop not found, opened profiles leak their view");
        return None;
    };
    Some(drop)
}

fn code_from(image: &Image, start: usize, end: usize) -> Option<Vec<Instruction>> {
    let bytes = image.read(start, end.checked_sub(start)?)?;
    Some(
        Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

fn update_workspace(app: *mut c_void, data: *mut c_void, vtable: &'static CallbackVtable) {
    let (Some(modals), id) = (MODALS.get(), WORKSPACE.load(Ordering::Relaxed)) else {
        return;
    };
    if id == 0 {
        return;
    }
    // SAFETY: update_entity leases the workspace and calls the closure with it and the app.
    unsafe {
        let update: extern "C" fn(*mut c_void, *const u64, *const u8, usize, *mut c_void, *const CallbackVtable) =
            transmute(modals.update);
        update(app, &id, WORKSPACE_TYPE.as_ptr(), WORKSPACE_TYPE.len(), data, vtable);
    }
}

fn api_slot(app: *mut c_void, api: AppApi, slot: usize) -> Option<usize> {
    // SAFETY: the getter returns null off the main thread or before the table is filled.
    unsafe {
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(api.0);
        let table = api(app);
        (!table.is_null()).then(|| table.add(slot).cast::<usize>().read())
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, PartialEq)]
pub enum ViewRefusal {
    NotLocated,
    NoWorkspace,
    NotHooked,
    Busy,
    NotOpen,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl ViewRefusal {
    pub fn describe(&self) -> &'static str {
        match self {
            ViewRefusal::NotLocated => "the modal view functions were not located on this build",
            ViewRefusal::NoWorkspace => "no workspace yet, open Equicord's Plugins page once first",
            ViewRefusal::NotHooked => "App::push_effect is not hooked, nothing runs on the main thread",
            ViewRefusal::Busy => "too many requests are waiting for the main thread",
            ViewRefusal::NotOpen => "no plugin modal is open",
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn queued(refused: crate::api::notifications::AppRefusal) -> ViewRefusal {
    match refused {
        crate::api::notifications::AppRefusal::NotHooked => ViewRefusal::NotHooked,
        crate::api::notifications::AppRefusal::Full => ViewRefusal::Busy,
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn views_ready() -> Result<(), ViewRefusal> {
    if VIEWS.get().is_none() || entity_read().is_none() {
        return Err(ViewRefusal::NotLocated);
    }
    match WORKSPACE.load(Ordering::Relaxed) {
        0 => Err(ViewRefusal::NoWorkspace),
        _ => Ok(()),
    }
}

// Draws our modal again on the main thread, for content that arrived after its last render.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn redraw_view() -> Result<(), ViewRefusal> {
    views_ready()?;
    if super::DISMISS.get().is_none() {
        return Err(ViewRefusal::NotLocated);
    }
    if !MODAL_OPEN.load(Ordering::Relaxed) || MODAL_VIEW.load(Ordering::Relaxed) == 0 {
        return Err(ViewRefusal::NotOpen);
    }
    crate::api::notifications::on_app(|app| {
        let (Some(&(_, _, _, notify)), view) = (super::DISMISS.get(), MODAL_VIEW.load(Ordering::Relaxed)) else {
            return;
        };
        // SAFETY: App::notify takes the app and the EntityId's two u32 halves.
        unsafe {
            let notify: extern "C" fn(*mut c_void, u32, u32) = transmute(notify);
            notify(app, view as u32, (view >> 32) as u32);
        }
    })
    .map_err(queued)
}

unsafe extern "C" fn on_view(action: *const [usize; 3], _event: *const c_void, _window: *mut c_void, app: *mut c_void) {
    // SAFETY: our GPUI closure captures a content builder and the &'static str it is called with.
    unsafe {
        let [content, name, len] = *action;
        let name = std::str::from_utf8_unchecked(std::slice::from_raw_parts(name as *const u8, len));
        *SHOWN.lock().unwrap_or_else(|err| err.into_inner()) = Some((name, transmute::<usize, Content>(content)));
    }
    update_workspace(app, std::ptr::null_mut(), &OPEN_VIEW_CALLBACK);
}

unsafe extern "C" fn on_open_view(
    _data: *mut c_void,
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let views = VIEWS.get().unwrap();
    let Some(open) = api_slot(app, views.api, views.open) else {
        return;
    };
    let weak = *lock(&WEAK);
    // AnyView: the strong entity handle, our render fn, then the type name.
    let mut view = [0usize; 7];
    // SAFETY: upgrade writes an Option<AnyEntity>, a zero first word is None. The
    // modal takes ownership of the strong handle and drops it when it closes.
    unsafe {
        let upgrade: extern "C" fn(*mut usize, *const [u8; 0x20]) = transmute(views.upgrade);
        upgrade(view.as_mut_ptr(), &weak);
        if view[0] == 0 {
            return;
        }
        view[4] = render_view as *const () as usize;
        view[5] = WORKSPACE_TYPE.as_ptr() as usize;
        view[6] = WORKSPACE_TYPE.len();
        let open: extern "C" fn(*mut c_void, *const SharedString, *const usize, *mut c_void) = transmute(open);
        open(
            workspace,
            &SharedString::new("equicord-plugin-modal"),
            view.as_ptr(),
            app,
        );
    }
    MODAL_OPEN.store(true, Ordering::Relaxed);
}

unsafe extern "C" fn render_view(sret: *mut u8, view: *const u8, window: *mut c_void, _app: *mut c_void) -> *mut u8 {
    let views = VIEWS.get().unwrap();
    if let Some(entity) = entity_read().map(|entity| entity.lookup) {
        // SAFETY: the AnyView starts with its entity id, which Entity::read passes to this
        // lookup the same way. Reading the entity in render lets its notify redraw the modal.
        unsafe {
            let [generation, slot] = view.cast::<[u32; 2]>().read_unaligned();
            MODAL_VIEW.store(u64::from(generation) | u64::from(slot) << 32, Ordering::Relaxed);
            let lookup: extern "C" fn(usize, u32, u32) -> *const u8 = transmute(entity.function);
            lookup(_app as usize + entity.entities, generation, slot);
        }
    }
    let (name, content) = lock(&SHOWN).unwrap_or(("", |g, _| g.div()));
    let mut modal = ModalBuffer([0; 0x400]);
    let mut built = ModalBuffer([0; 0x400]);
    let mut body = with_window(_app, window, || super::render_with_app(_app, || content(&Gpui, name)));
    // SAFETY: the Modal builders move their inputs; both buffers fit the Modal.
    unsafe {
        let new: extern "C" fn(*mut u8, *const SharedString) = transmute(views.modal_new);
        new(modal.0.as_mut_ptr(), &SharedString::new(name));
        if let Some(&field) = SIZE_FIELD.get() {
            modal.0[field] = ModalSize::Large as u8;
        }
        Gpui.callback(modal.0.as_mut_ptr().add(views.on_close), [0; 3], &VIEW_CLOSE_CALLBACK);
        let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(views.modal_child);
        child(built.0.as_mut_ptr(), modal.0.as_mut_ptr(), body.0.as_mut_ptr());
        let into_any: extern "C" fn(*mut u8, *mut u8) = transmute(views.modal_any);
        into_any(sret, built.0.as_mut_ptr());
    }
    sret
}

unsafe extern "C" fn on_view_close(_action: *const usize, _window: *mut c_void, app: *mut c_void) {
    update_workspace(app, std::ptr::null_mut(), &CLOSE_VIEW_CALLBACK);
}

unsafe extern "C" fn on_close_view(
    _data: *mut c_void,
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let Some(close) = VIEWS.get().and_then(|views| api_slot(app, views.api, views.close)) else {
        return;
    };
    // SAFETY: the close slot takes the leased api Workspace and the app.
    let close: extern "C" fn(*mut c_void, *mut c_void) = unsafe { transmute(close) };
    close(workspace, app);
    MODAL_OPEN.store(false, Ordering::Relaxed);
}

#[cfg(windows)]
pub fn set_panel(panel: Panel, closed: fn()) {
    let _ = PANEL.set((panel, closed));
}

#[cfg(windows)]
// The modal slots read only the weak account window Workspace at the start of the
// app API Workspace, so a stand-in with that handle opens and closes like the real one.
fn stand_in() -> Option<[u64; 0x40]> {
    let handle = crate::api::actions::workspace()?;
    let mut workspace = [0u64; 0x40];
    workspace[..4].copy_from_slice(&handle);
    Some(workspace)
}

#[cfg(windows)]
fn notify(app: *mut c_void, view: u64) {
    let Some(&(_, _, _, notify)) = super::DISMISS.get() else {
        return;
    };
    // SAFETY: App::notify takes the app and the EntityId's two u32 halves.
    unsafe {
        let notify: extern "C" fn(*mut c_void, u32, u32) = transmute(notify);
        notify(app, view as u32, (view >> 32) as u32);
    }
}

#[cfg(windows)]
pub fn open_panel() -> Result<(), ViewRefusal> {
    if VIEWS.get().is_none() || entity_read().is_none() || PANEL.get().is_none() {
        return Err(ViewRefusal::NotLocated);
    }
    if stand_in().is_none() {
        return Err(ViewRefusal::NoWorkspace);
    }
    crate::api::notifications::on_app(|app| {
        let (Some(views), Some(workspace)) = (VIEWS.get(), stand_in()) else {
            return;
        };
        let Some(open) = api_slot(app, views.api, views.open) else {
            return;
        };
        let mut view = [0usize; 7];
        // SAFETY: upgrade writes an Option<AnyEntity>, a zero first word is None. The modal
        // takes over the strong handle and drops it when it closes.
        unsafe {
            let upgrade: extern "C" fn(*mut usize, *const u64) = transmute(views.upgrade);
            upgrade(view.as_mut_ptr(), workspace.as_ptr());
            if view[0] == 0 {
                return;
            }
            view[4] = render_panel as *const () as usize;
            view[5] = DESKTOP_WORKSPACE_TYPE.as_ptr() as usize;
            view[6] = DESKTOP_WORKSPACE_TYPE.len();
            let open: extern "C" fn(*const u64, *const SharedString, *const usize, *mut c_void) = transmute(open);
            open(
                workspace.as_ptr(),
                &SharedString::new("equicord-plugin-panel"),
                view.as_ptr(),
                app,
            );
        }
        PANEL_OPEN.store(true, Ordering::Relaxed);
    })
    .map_err(queued)
}

#[cfg(windows)]
pub fn close_panel() -> Result<(), ViewRefusal> {
    crate::api::notifications::on_app(close_panel_now).map_err(queued)
}

#[cfg(windows)]
fn close_panel_now(app: *mut c_void) {
    if !PANEL_OPEN.swap(false, Ordering::Relaxed) {
        return;
    }
    let (Some(close), Some(workspace)) = (
        VIEWS.get().and_then(|views| api_slot(app, views.api, views.close)),
        stand_in(),
    ) else {
        return;
    };
    // SAFETY: the close slot takes an app API Workspace, of which it reads only the weak handle, and the app.
    let close: extern "C" fn(*const u64, *mut c_void) = unsafe { transmute(close) };
    close(workspace.as_ptr(), app);
}

#[cfg(windows)]
pub fn redraw_all() -> Result<(), ViewRefusal> {
    if !MODAL_OPEN.load(Ordering::Relaxed) && !PANEL_OPEN.load(Ordering::Relaxed) {
        return Err(ViewRefusal::NotOpen);
    }
    crate::api::notifications::on_app(|app| {
        for (open, view) in [(&MODAL_OPEN, &MODAL_VIEW), (&PANEL_OPEN, &PANEL_VIEW)] {
            if open.load(Ordering::Relaxed) && view.load(Ordering::Relaxed) != 0 {
                notify(app, view.load(Ordering::Relaxed));
            }
        }
    })
    .map_err(queued)
}

#[cfg(windows)]
unsafe extern "C" fn render_panel(sret: *mut u8, view: *const u8, window: *mut c_void, app: *mut c_void) -> *mut u8 {
    let views = VIEWS.get().unwrap();
    if let Some(entity) = entity_read().map(|entity| entity.lookup) {
        // SAFETY: as in render_view, the AnyView starts with its entity id.
        unsafe {
            let [generation, slot] = view.cast::<[u32; 2]>().read_unaligned();
            PANEL_VIEW.store(u64::from(generation) | u64::from(slot) << 32, Ordering::Relaxed);
            let lookup: extern "C" fn(usize, u32, u32) -> *const u8 = transmute(entity.function);
            lookup(app as usize + entity.entities, generation, slot);
        }
    }
    let (title, size, mut body) = match PANEL.get() {
        Some(&(panel, _)) => with_window(app, window, || super::render_with_app(app, || panel(&Gpui))),
        None => ("", ModalSize::Large, Gpui.div()),
    };
    let mut modal = ModalBuffer([0; 0x400]);
    let mut built = ModalBuffer([0; 0x400]);
    // SAFETY: the Modal builders move their inputs; both buffers fit the Modal.
    unsafe {
        let new: extern "C" fn(*mut u8, *const SharedString) = transmute(views.modal_new);
        new(modal.0.as_mut_ptr(), &SharedString::new(title));
        if let Some(&field) = SIZE_FIELD.get() {
            modal.0[field] = size as u8;
        }
        Gpui.callback(modal.0.as_mut_ptr().add(views.on_close), [0; 3], &PANEL_CLOSE_CALLBACK);
        let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(views.modal_child);
        child(built.0.as_mut_ptr(), modal.0.as_mut_ptr(), body.0.as_mut_ptr());
        let into_any: extern "C" fn(*mut u8, *mut u8) = transmute(views.modal_any);
        into_any(sret, built.0.as_mut_ptr());
    }
    sret
}

#[cfg(windows)]
unsafe extern "C" fn on_panel_close(_action: *const usize, _window: *mut c_void, app: *mut c_void) {
    close_panel_now(app);
    if let Some(&(_, closed)) = PANEL.get() {
        closed();
    }
}

// ASM: the host key thunk is `call reader; mov rcx, rax; add rsp; jmp leaf`, the leaf loads two Workspace fields and jumps to the rax:rdx key helper.
fn prepare_scope(image: &Image) -> Result<usize, String> {
    let (args, _) = abi(image);
    let mut readers: Vec<usize> = image
        .string_refs(WORKSPACE_TYPE.as_bytes())
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    readers.sort_unstable();
    readers.dedup();
    choose(readers, Survivors::One, |reader| {
        let lookup = *direct_calls(image, reader, 0x10, false)?
            .first()
            .ok_or("no entity lookup")?;
        let head = code(image, lookup, 0x20)?;
        if !reads_app_and_entity_id(&head, args[0]) {
            return Err(format!("{lookup:#x} does not read an app and an entity id"));
        }
        choose(image.callers(reader), Survivors::One, |site| {
            host_key_thunk(image, site, args)
        })
        .named("host key thunk")
    })
    .named("workspace host key fn")
}

fn reads_app_and_entity_id(lookup: &[Instruction], app: Register) -> bool {
    let head: Vec<_> = lookup
        .iter()
        .take_while(|ins| !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp | Mnemonic::Ret))
        .collect();
    let loads = |at: u64, size: MemorySize| {
        head.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op1_kind() == OpKind::Memory
                && ins.memory_base() == app
                && ins.memory_index() == Register::None
                && ins.memory_displacement64() == at
                && ins.memory_size() == size
        })
    };
    loads(0, MemorySize::UInt64)
        && (loads(8, MemorySize::UInt64) || (loads(8, MemorySize::UInt32) && loads(12, MemorySize::UInt32)))
}

const MAX_INSTRUCTION: usize = 15;

fn host_key_thunk(image: &Image, site: usize, args: [Register; 4]) -> Result<usize, String> {
    let start = image.function_start(site).ok_or("thunk outside a function")?;
    if site - start > MAX_INSTRUCTION {
        return Err(format!("{site:#x} is not a read then jump thunk"));
    }
    let thunk = code(image, start, site + 0x20 - start)?;
    let call = thunk
        .iter()
        .position(|ins| ins.ip() as usize == site)
        .ok_or("thunk call not decoded")?;
    let leaf = match &thunk[call..] {
        [_, mov, _, jmp, ..]
            if call <= 1
                && mov.mnemonic() == Mnemonic::Mov
                && mov.op0_register() == args[0]
                && mov.op1_register() == Register::RAX
                && jmp.mnemonic() == Mnemonic::Jmp =>
        {
            branch_target(image, jmp)
        }
        _ => None,
    }
    .ok_or_else(|| format!("{site:#x} is not a read then jump thunk"))?;
    let helper = match code(image, leaf, 0x20)?.as_slice() {
        [load, field, mov, jmp, ..]
            if load.mnemonic() == Mnemonic::Mov
                && load.op0_register() == Register::RAX
                && load.memory_base() == args[0]
                && field.mnemonic() == Mnemonic::Lea
                && field.op0_register() == args[1]
                && field.memory_base() == args[0]
                && mov.op0_register() == args[0]
                && mov.op1_register() == Register::RAX
                && jmp.mnemonic() == Mnemonic::Jmp =>
        {
            branch_target(image, jmp)
        }
        _ => None,
    }
    .ok_or_else(|| format!("{leaf:#x} is not a Workspace field leaf"))?;
    let pair = code(image, helper, 0x20)?
        .into_iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
        .any(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_register() == Register::RDX
                && ins.op1_register() == Register::RAX
        });
    if !pair {
        return Err(format!("{helper:#x} does not return a pair"));
    }
    let used = image.callers(start).into_iter().any(|caller| {
        code(image, caller, 0x20).is_ok_and(|after| {
            after.iter().skip(1).take(4).any(|ins| {
                ins.op_count() > 1 && ins.op1_kind() == OpKind::Register && ins.op1_register() == Register::RDX
            })
        })
    });
    if !used {
        return Err(format!("no caller of {start:#x} reads the second word of the key"));
    }
    Ok(start)
}

fn prepare_avatars(image: &Image) -> Result<Avatars, String> {
    let (_, args32) = abi(image);
    // Avatar::new(&str) is called right before this lea, then the image calls.
    let site = anchor(image, b"a11y-preview-status")?;
    let (start, end) = image.function_bounds(site).ok_or("avatar preview function missing")?;
    let (before, after): (Vec<_>, Vec<_>) = code(image, start, end - start)?
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Call)
        .filter_map(|ins| {
            Some((
                ins.ip() as usize,
                *direct_calls(image, ins.ip() as usize, ins.len(), false).ok()?.first()?,
            ))
        })
        .filter(|&(_, target)| !(start..end).contains(&target))
        .partition(|&(at, _)| at < site);
    let (Some(&(_, new)), [_, (_, from_string), setters @ ..]) = (before.last(), after.as_slice()) else {
        return Err("avatar preview calls missing".to_owned());
    };
    // Avatar::new sets the ring (none) and the size index (3, 32px) with one word
    // store, `mov word [reg+imm32], 0x3ff`; the size is its high byte.
    let size = code(image, new, 0x100)?
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.op1_kind() == OpKind::Immediate16
                && ins.immediate16() == 0x3ff
        })
        .map(|ins| ins.memory_displacement64() as usize + 1)
        .ok_or("Avatar size field missing")?;
    let name = b"mana_gpui::components::avatar::Avatar";
    let converts: Vec<_> = after
        .iter()
        .map(|&(_, target)| target)
        .filter(|&at| {
            code(image, at, 0x80).is_ok_and(|body| {
                body.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Lea
                        && ins.memory_base() == Register::RIP
                        && image.read(ins.memory_displacement64() as usize, name.len()) == Some(&name[..])
                })
            })
        })
        .collect();
    let [into_any] = converts.as_slice() else {
        return Err(format!(
            "Avatar into AnyElement not unique ({} matches)",
            converts.len()
        ));
    };
    let into_any = *into_any;
    let copied_len = |setter: usize| {
        code(image, setter, 0x100).ok()?.windows(4).find_map(|copy| {
            mov_imm32(&copy[0], args32[2]).filter(|_| copy[1..].iter().any(|ins| ins.mnemonic() == Mnemonic::Call))
        })
    };
    let (flag, source, avatar_len) = setters
        .windows(2)
        .find_map(|pair| Some((pair[0].1, pair[1].1, copied_len(pair[1].1)?)))
        .ok_or("Avatar size missing from its source setter")?;
    if size >= avatar_len || avatar_len > size_of::<AvatarBuffer>() {
        return Err(format!(
            "Avatar is 0x{avatar_len:x} bytes with its size index at 0x{size:x}, expected at most 0x{:x}",
            size_of::<AvatarBuffer>()
        ));
    }
    let url = crate::api::users::avatar_url_builder(image)?;
    let options = image.callers(url).into_iter().any(|site| {
        let Some(start) = image.function_start(site) else {
            return false;
        };
        code(image, start, site - start).is_ok_and(|before| {
            let near = &before[before.len().saturating_sub(16)..];
            near.iter().any(|scale| {
                scale.mnemonic() == Mnemonic::Mov
                    && scale.memory_size() == MemorySize::UInt32
                    && scale.memory_displacement64() == 4
                    && scale.op1_kind() == OpKind::Immediate32
                    && scale.immediate32() == 1.0f32.to_bits()
                    && near.iter().any(|flags| {
                        flags.op0_kind() == OpKind::Memory
                            && flags.memory_size() == MemorySize::UInt16
                            && flags.memory_base() == scale.memory_base()
                            && flags.memory_displacement64() == 8
                    })
            })
        })
    });
    if !options {
        return Err("avatar url options changed".to_owned());
    }
    let mut sessions: Vec<usize> = image
        .string_refs(b"call for an ended sign-in; using its connection")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    sessions.dedup();
    let [session] = sessions[..] else {
        return Err(format!("session_lookup not unique ({} matches)", sessions.len()));
    };
    Ok(Avatars {
        session,
        url,
        image: *from_string,
        image_flag: flag,
        new,
        source,
        into_any,
        size,
    })
}

// The profile card's View Full Profile calls an app API slot through a wrapper that
// reads it right after the getter. The card is one of the calls of the function that
// holds the render.rs location.
fn prepare_profile(image: &Image, api: AppApi, api_callers: &[usize]) -> Result<Profile, String> {
    let mut cards = Vec::new();
    for site in image.column_refs(b"nav/profile/render.rs", 47) {
        let (start, end) = image
            .function_bounds(site)
            .ok_or("profile render function has no unwind info")?;
        cards.extend(direct_calls(image, start, end - start, false)?);
    }
    cards.sort_unstable();
    cards.dedup();
    choose(cards, Survivors::One, |card| profile_at(image, api, api_callers, card)).named("profile card")
}

fn profile_at(image: &Image, api: AppApi, api_callers: &[usize], card: usize) -> Result<Profile, String> {
    let [context] = direct_calls(image, card, 0x80, true)?[..] else {
        return Err("profile context missing".to_owned());
    };
    let (args, _) = abi(image);
    let (_, context_end) = image
        .function_bounds(context)
        .ok_or("profile context has no unwind info")?;
    let body = code(image, context, (context_end - context).min(0x300))?;
    let store = |ins: &Instruction| {
        ins.op0_kind() == OpKind::Memory && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
    };
    let clears = |ins: &Instruction| {
        store(ins)
            && match ins.mnemonic() {
                Mnemonic::Mov => ins.op1_kind() == OpKind::Immediate8,
                Mnemonic::And => ins.op1_kind() == OpKind::Immediate8to16 && ins.immediate8to16() == 0,
                _ => false,
            }
    };
    let flag = body
        .windows(2)
        .find(|pair| {
            pair[0].mnemonic() == Mnemonic::Mov
                && store(&pair[0])
                && pair[0].op1_kind() == OpKind::Register
                && pair[0].memory_size() == MemorySize::UInt8
                && clears(&pair[1])
                && pair[1].memory_base() == pair[0].memory_base()
        })
        .ok_or("profile context flag missing")?[1]
        .memory_displacement64() as usize;
    if flag >= 0x58 {
        return Err("profile layout changed".to_owned());
    }
    let tests_context = |wrapper: usize| {
        code(image, wrapper, 0x40).is_ok_and(|head| {
            head.iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
                .any(|ins| {
                    ins.mnemonic() == Mnemonic::Cmp
                        && ins.memory_base() == args[1]
                        && ins.memory_size() == MemorySize::UInt8
                        && ins.memory_displacement64() as usize == flag + 1
                })
        })
    };
    let mut wrappers: Vec<usize> = image
        .callers(context)
        .into_iter()
        .filter_map(|at| direct_calls(image, at, 0x40, true).ok()?.get(1).copied())
        .chain(
            api_callers
                .iter()
                .filter_map(|&at| image.function_start(at))
                .filter(|&wrapper| tests_context(wrapper)),
        )
        .collect();
    wrappers.sort_unstable();
    wrappers.dedup();
    let (wrapper, slot) = choose(wrappers, Survivors::One, |wrapper| {
        profile_slot(image, api.0, wrapper, args)
    })
    .named("profile card wrapper")?;
    if slot > 0x4000 {
        return Err("profile layout changed".to_owned());
    }
    Ok(Profile {
        api,
        slot,
        context,
        flag,
        wrapper,
        image: (image.base, image.size),
    })
}

fn profile_slot(image: &Image, api: usize, wrapper: usize, args: [Register; 4]) -> Result<(usize, usize), String> {
    let instructions = code(image, wrapper, 0x100)?;
    let getter = instructions
        .iter()
        .position(|ins| direct_calls(image, ins.ip() as usize, ins.len(), false).is_ok_and(|calls| calls == [api]))
        .ok_or("profile getter missing")?;
    let slot = instructions[getter..]
        .iter()
        .find(|ins| {
            (ins.mnemonic() == Mnemonic::Call || ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::RAX)
                && ins.memory_base() == Register::RAX
        })
        .ok_or("profile slot missing")?
        .memory_displacement64() as usize;
    let call = getter
        + 1
        + instructions[getter + 1..]
            .iter()
            .position(|ins| ins.mnemonic() == Mnemonic::Call)
            .ok_or("profile slot call missing")?;
    let sysv = args[0] == Register::RDI;
    let (registers, stack) = if sysv { (6, 0) } else { (4, 0x20) };
    let mut slots: Vec<u64> = instructions[getter..call]
        .iter()
        .filter(|ins| {
            ins.mnemonic() != Mnemonic::Push
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_base() == Register::RSP
                && ins.memory_index() == Register::None
                && (stack..stack + 0x40).contains(&ins.memory_displacement64())
        })
        .map(|ins| ins.memory_displacement64())
        .collect();
    slots.sort_unstable();
    slots.dedup();
    let pushed = if sysv {
        instructions[getter..call]
            .iter()
            .fold(0usize, |depth, ins| match ins.mnemonic() {
                Mnemonic::Push => depth + 1,
                Mnemonic::Pop => depth.saturating_sub(1),
                _ => depth,
            })
    } else {
        0
    };
    if registers + slots.len() + pushed != 9 {
        return Err(format!(
            "profile slot takes {} arguments, expected 9",
            registers + slots.len() + pushed
        ));
    }
    Ok((wrapper, slot))
}

// Discord sets a tooltip on the devtools "Already subscribed" button with
// tooltip_text then tooltip; their stores give the field offsets.
fn prepare_tooltip(image: &Image) -> Result<Tooltip, String> {
    let (args, _) = abi(image);
    let site = anchor(image, b"DESKTOP_DEVTOOLS_PAYMENT_FLOW_ALREADY_SUBSCRIBED")?;
    let calls = direct_calls(image, site, 0x70, false)?;
    let [_, text, position, ..] = calls.as_slice() else {
        return Err("tooltip setters missing".to_owned());
    };
    let text = code(image, *text, 0x40)?
        .iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Lea && ins.memory_base() == args[1])
        .map(|ins| ins.memory_displacement64() as usize);
    let position = code(image, *position, 0x60)?
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
                && ins.op1_kind() == OpKind::Immediate8
                && ins.immediate8() == 0
        })
        .map(|ins| ins.memory_displacement64() as usize);
    match (text, position) {
        (Some(text), Some(position)) => Ok(Tooltip { text, position }),
        _ => Err("tooltip fields missing".to_owned()),
    }
}

fn prepare_inputs(image: &Image, lookup: EntityLookup) -> Result<Inputs, String> {
    let (_, args32) = abi(image);
    // The platform picker creates its FieldState right before this string, then sets
    // its value and drops its Context's weak handle.
    let picker = anchor(image, b"8080")?;
    let (start, _) = image.function_bounds(picker).ok_or("platform picker missing")?;
    let state_new = *direct_calls(image, start, picker - start, false)?
        .last()
        .ok_or("FieldState::new missing")?;
    let [field_value, drop, ..] = direct_calls(image, picker, 0x40, false)?[..] else {
        return Err("FieldState value setter missing".to_owned());
    };
    // Each crate keeps an identical copy of cx.new(|cx| FieldState::new(window, cx)),
    // the only callers that drop that handle right after FieldState::new.
    let mut copies: Vec<(usize, usize)> = image
        .callers(state_new)
        .into_iter()
        .filter(|&at| direct_calls(image, at, 0x40, false).is_ok_and(|calls| calls.get(1) == Some(&drop)))
        .filter_map(|at| image.function_bounds(at))
        .collect();
    copies.sort_unstable();
    copies.dedup();
    let field_new = match copies.as_slice() {
        [.., (start, end)] if copies.iter().all(|copy| copy.1 - copy.0 == end - start) => *start,
        _ => return Err(format!("FieldState constructor not found ({} matches)", copies.len())),
    };
    let setter = code(image, field_value, 0xc0)?;
    let value_at = setter
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Lea
                && !matches!(ins.memory_base(), Register::RBP | Register::RSP | Register::RIP)
        })
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or("FieldState value field missing")?;
    let field_size = setter
        .iter()
        .find_map(|ins| mov_imm32(ins, Register::ECX))
        .ok_or("FieldState size missing")?;
    let (input_new, input_child) = match anchor(image, b"ti-helper") {
        // Discord's text input story: its three fields, the layout, TextInput::new, label,
        // description, helper, then the Div child.
        Ok(story) => {
            let story = direct_calls(image, story, 0x260, false)?;
            let [_, _, _, _, _, _, _, _, input_new, _, _, _, input_child, ..] = story[..] else {
                return Err("text input story calls missing".to_owned());
            };
            (input_new, input_child)
        }
        // Without the stories: the login email field's last call before its label is
        // TextInput::new, and a two-call Div child wraps the into_any naming the type.
        Err(_) => {
            let label = anchor(image, b"FORM_LABEL_EMAIL_OR_PHONE_NUMBER")?;
            let start = image.function_start(label).ok_or("login form outside a function")?;
            let input_new = *direct_calls(image, start, label - start, false)?
                .last()
                .ok_or("TextInput::new missing")?;
            let into_any: Vec<usize> = hosted_type(image, "text_input::TextInput")?
                .into_iter()
                .flat_map(|name| image.lea_refs(name))
                .filter_map(|site| image.function_start(site))
                .filter(|&start| {
                    code(image, start, 0x20)
                        .is_ok_and(|code| code.iter().any(|ins| mov_imm32(ins, args32[2]).is_some()))
                })
                .collect();
            let [into_any] = into_any[..] else {
                return Err(format!("TextInput into_any not unique ({} matches)", into_any.len()));
            };
            let input_child = image
                .callers(into_any)
                .into_iter()
                .filter_map(|at| image.function_bounds(at).map(|(start, end)| (at, start, end)))
                .find(|&(at, start, end)| {
                    at - start < 0x40
                        && direct_calls(image, start, end - start, true)
                            .is_ok_and(|calls| calls.len() == 2 && calls[0] == into_any)
                        && code(image, start, end - start).is_ok_and(|code| {
                            code.iter()
                                .any(|ins| ins.op1_kind() == OpKind::Immediate32 && ins.immediate32() == 0x88)
                        })
                })
                .ok_or("TextInput Div child missing")?
                .1;
            (input_new, input_child)
        }
    };
    let input_size = text_input_size(image, input_child)?;
    if value_at + size_of::<SharedString>() > field_size
        || field_size > size_of::<InputBuffer>()
        || input_size > size_of::<InputBuffer>()
    {
        return Err("text input layout changed".to_owned());
    }
    Ok(Inputs {
        lookup,
        field_new,
        field_value,
        value_at,
        field_size,
        input_new,
        input_child,
    })
}

fn text_input_size(image: &Image, input_child: usize) -> Result<usize, String> {
    let (_, args32) = abi(image);
    let into_any = *direct_calls(image, input_child, 0x40, false)?
        .first()
        .ok_or("TextInput into AnyElement missing")?;
    code(image, into_any, 0x20)?
        .iter()
        .find_map(|ins| mov_imm32(ins, args32[2]))
        .ok_or_else(|| "TextInput size missing".to_owned())
}

// Phoenix passes this string to the setter as a field's placeholder.
fn prepare_placeholder(image: &Image, inputs: &Inputs) -> Result<usize, String> {
    let site = anchor(image, b"The build's app id")?;
    let setter = *direct_calls(image, site, 0x40, false)?
        .first()
        .ok_or("FieldState placeholder setter missing")?;
    let moves_state = code(image, setter, 0x180)?
        .iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
        .any(|ins| copies(ins, inputs.field_size));
    match setter != inputs.field_value && moves_state {
        true => Ok(setter),
        false => Err("FieldState placeholder setter not found".to_owned()),
    }
}

fn prepare_views(image: &Image, app_api: AppApi, api_callers: &[usize], div_into_any: usize) -> Result<Views, String> {
    let AppApi(api) = app_api;
    let (args, args32) = abi(image);
    let (modal_any, modal_size) = modal_into_any(image, args32)?;
    if !(MODAL_MIN..=size_of::<ModalBuffer>()).contains(&modal_size) {
        return Err(format!("Modal size {modal_size:#x} does not fit a Modal"));
    }
    let methods = modal_methods(image, modal_size)?;
    let setters = on_close_setters(image, &methods, modal_size)?;
    let closes: Vec<(&OnCloseSetter, Result<usize, String>)> = setters
        .iter()
        .map(|setter| (setter, close_slot(image, api, setter.vtable, args)))
        .collect();
    let (on_close, close) = choose(&closes, Survivors::Agree, |(setter, close)| {
        close.clone().map(|close| (setter.field, close))
    })
    .named("Modal on_close field and close slot")?;
    let closing = closes
        .iter()
        .filter(|(_, close)| close.is_ok())
        .flat_map(|(setter, _)| image.callers(setter.function));
    let modal_new = choose(closing, Survivors::Agree, |site| {
        modal_new_before(image, site, on_close, args)
    })
    .named("Modal::new")?;
    let modal_child = modal_child(image, &methods, div_into_any, modal_new, args)?;
    let mut wrappers: Vec<usize> = api_callers
        .iter()
        .filter_map(|&site| image.function_start(site))
        .collect();
    wrappers.sort_unstable();
    wrappers.dedup();
    let open = choose(wrappers, Survivors::Agree, |wrapper| {
        open_slot(image, api, wrapper, args)
    })
    .named("view open slot")?;
    // Server Settings upgrades its weak Workspace handle before anything else.
    let settings = image
        .function_start(anchor(image, b"Server Settings opened from a live app workspace")?)
        .ok_or("Server Settings opener missing")?;
    let upgrade = *direct_calls(image, settings, 0x100, false)?
        .first()
        .ok_or("upgrade missing")?;
    let views = Views {
        api: app_api,
        open,
        close,
        upgrade,
        modal_new,
        modal_child,
        modal_any,
        on_close,
    };
    if on_close.checked_add(0x10).is_none_or(|end| end > modal_size) {
        return Err(format!("on_close field {on_close:#x} lies outside the Modal"));
    }
    if open > 0x4000 || close > 0x4000 {
        return Err(format!("view slots {open:#x} and {close:#x} lie past the app API"));
    }
    Ok(views)
}

const MODAL_MIN: usize = 0x100;

// Modals that set their size after building: devtools log import and add account (lg), boosting video (xxl).
fn size_field(image: &Image, modal_size: usize) -> Result<usize, String> {
    let writers: [(&[u8], u8); 3] = [
        (b"devtools-overlay-logging-import-json", 2),
        (b"MULTI_ACCOUNT_LOGIN_SUBTITLE", 2),
        (b"video-modal-video", 4),
    ];
    choose(writers, Survivors::Agree, |(key, size)| {
        let site = anchor(image, key)?;
        let start = image.function_start(site).ok_or("size writer outside a function")?;
        let near = site.saturating_sub(0x100)..site + 0x100;
        let fields = code(image, start, near.end - start)?
            .iter()
            .filter(|ins| {
                near.contains(&(ins.ip() as usize))
                    && ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Memory
                    && ins.memory_size() == MemorySize::UInt8
                    && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
                    && ins.op1_kind() == OpKind::Immediate8
                    && ins.immediate8() == size
            })
            .map(|ins| ins.memory_displacement64() as usize)
            .filter(|&field| (MODAL_MIN..modal_size).contains(&field))
            .collect();
        unique(fields, "Modal size store")
    })
    .named("Modal size field")
}

fn modal_into_any(image: &Image, args32: [Register; 4]) -> Result<(usize, usize), String> {
    let sites = hosted_type(image, "modal::Modal")?
        .into_iter()
        .flat_map(|string| image.lea_refs(string));
    choose(sites, Survivors::Agree, |site| {
        let start = image.function_start(site).ok_or("type name outside a function")?;
        let body = code(image, start, site - start)?;
        let copy = body
            .iter()
            .position(|ins| ins.mnemonic() == Mnemonic::Call)
            .ok_or("no call before the type name")?;
        body[..copy]
            .iter()
            .find_map(|ins| mov_imm32(ins, args32[2]))
            .map(|size| (start, size))
            .ok_or_else(|| "no copy size before the first call".to_owned())
    })
    .named("Modal into AnyElement")
}

fn modal_methods(image: &Image, modal_size: usize) -> Result<Vec<usize>, String> {
    let mut size = vec![0xB9];
    size.extend_from_slice(&(modal_size as u32).to_le_bytes());
    let mut functions: Vec<usize> = image
        .find_code(&size)
        .ok_or("no code section")?
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    functions.sort_unstable();
    functions.dedup();
    match functions.is_empty() {
        true => Err(format!("no Modal method copies {modal_size:#x} bytes")),
        false => Ok(functions),
    }
}

fn copies(ins: &Instruction, size: usize) -> bool {
    mov_imm32(ins, Register::ECX) == Some(size)
}

fn modal_child(
    image: &Image,
    methods: &[usize],
    div_into_any: usize,
    modal_new: usize,
    args: [Register; 4],
) -> Result<usize, String> {
    let reaches = |target: usize| {
        target == div_into_any
            || code(image, target, 8).is_ok_and(|thunk| {
                thunk.first().is_some_and(|jump| {
                    jump.mnemonic() == Mnemonic::Jmp && branch_target(image, jump) == Some(div_into_any)
                })
            })
    };
    let starts_empty_vec = |field: usize| {
        code(image, modal_new, 0x200).is_ok_and(|body| {
            body.iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                .any(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && matches!(ins.memory_base(), base if base == Register::RAX || base == args[0])
                        && Some(ins.memory_displacement64() as usize) == field.checked_add(8)
                        && ins.op1_kind() == OpKind::Immediate32to64
                        && ins.immediate32to64() == 8
                })
        })
    };
    let children: Vec<usize> = methods
        .iter()
        .copied()
        .filter(|&method| {
            code(image, method, 0x80).is_ok_and(|body| {
                let body: Vec<&Instruction> = body.iter().take_while(|ins| ins.mnemonic() != Mnemonic::Ret).collect();
                let calls: Vec<usize> = body.iter().filter_map(|ins| call_target(image, ins)).collect();
                let pushed = body.iter().rev().find(|ins| {
                    ins.mnemonic() == Mnemonic::Lea
                        && ins.op0_register() == args[0]
                        && !matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP)
                });
                matches!(calls[..], [into_any, _] if reaches(into_any))
                    && pushed.is_some_and(|lea| starts_empty_vec(lea.memory_displacement64() as usize))
            })
        })
        .collect();
    if children.is_empty() {
        return Err("Modal::child for a Div not found: no Modal method has its shape".to_owned());
    }
    let sites = image.callers(modal_new);
    if sites.is_empty() {
        return Err("Modal::child for a Div not found: Modal::new has no callers".to_owned());
    }
    const FIRST_METHODS: usize = 6;
    const CHAIN_WINDOW: usize = 0x400;
    let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
    for site in sites {
        let Some(code) = image
            .function_bounds(site)
            .and_then(|(_, end)| image.decoder(site, (end - site).min(CHAIN_WINDOW)))
        else {
            continue;
        };
        let mut called: Vec<usize> = code
            .into_iter()
            .filter_map(|ins| call_target(image, &ins))
            .filter(|callee| methods.binary_search(callee).is_ok())
            .take(FIRST_METHODS)
            .filter(|callee| children.contains(callee))
            .collect();
        called.sort_unstable();
        called.dedup();
        for child in called {
            *uses.entry(child).or_default() += 1;
        }
    }
    most_used(uses).map_err(|refusal| format!("Modal::child for a Div {refusal}"))
}

fn most_used(uses: BTreeMap<usize, usize>) -> Result<usize, String> {
    const MIN_USES: usize = 3;
    let mut ranked: Vec<(usize, usize)> = uses.into_iter().map(|(child, count)| (count, child)).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    match ranked[..] {
        [] => Err("not among the first methods called after Modal::new".to_owned()),
        [(first, _), ..] if first < MIN_USES => Err(format!("called after Modal::new only {first} times")),
        [(_, child)] => Ok(child),
        [(first, child), (second, _), ..] if first >= 2 * second => Ok(child),
        [(first, _), (second, _), ..] => Err(format!("not clear ({first} uses against {second})")),
    }
}

struct OnCloseSetter {
    function: usize,
    field: usize,
    vtable: usize,
}

fn on_close_setters(image: &Image, methods: &[usize], modal_size: usize) -> Result<Vec<OnCloseSetter>, String> {
    let setters: Vec<OnCloseSetter> = methods
        .iter()
        .copied()
        .filter_map(|function| {
            let (start, end) = image.function_bounds(function)?;
            let body = code(image, start, (end - start).min(0x200)).ok()?;
            let body: Vec<Instruction> = body
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                .collect();
            let size = body.iter().rposition(|ins| copies(ins, modal_size))?;
            if !body[size..]
                .iter()
                .any(|ins| ins.mnemonic() == Mnemonic::Movsb && ins.has_rep_prefix())
            {
                return None;
            }
            let mut lea = (Register::None, 0);
            let mut stores = Vec::new();
            for &ins in &body[..size] {
                if ins.mnemonic() == Mnemonic::Lea && ins.memory_base() == Register::RIP {
                    lea = (ins.op0_register(), ins.memory_displacement64() as usize);
                } else if ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Memory
                    && ins.op1_kind() == OpKind::Register
                    && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
                {
                    let vtable = if ins.op1_register() == lea.0 { lea.1 } else { 0 };
                    stores.push((ins.memory_displacement64() as usize, vtable));
                }
            }
            stores.iter().find_map(|&(field, _)| {
                stores
                    .iter()
                    .find(|&&(next, vtable)| Some(next) == field.checked_add(8) && vtable != 0)
                    .map(|&(_, vtable)| OnCloseSetter {
                        function,
                        field,
                        vtable,
                    })
            })
        })
        .collect();
    match setters.is_empty() {
        true => Err("no Modal method stores a closure and its vtable".to_owned()),
        false => Ok(setters),
    }
}

fn close_slot(image: &Image, api: usize, vtable: usize, args: [Register; 4]) -> Result<usize, String> {
    let call = image.read_usize(vtable + 0x20).ok_or("closure vtable outside image")?;
    let close_fn = match code(image, call, 9)?.as_slice() {
        [mov, jump, ..]
            if mov.mnemonic() == Mnemonic::Mov
                && mov.op0_register() == args[1]
                && mov.op1_register() == args[2]
                && jump.mnemonic() == Mnemonic::Jmp =>
        {
            branch_target(image, jump).ok_or("closure shim jumps outside image")?
        }
        _ => return Err("closure shim changed".to_owned()),
    };
    let close_code = code(image, close_fn, 0x200)?;
    let getter = close_code
        .iter()
        .position(|ins| direct_calls(image, ins.ip() as usize, ins.len(), false).is_ok_and(|calls| calls == [api]))
        .ok_or("closure does not call the API getter")?;
    close_code[getter..]
        .iter()
        .find(|ins| {
            (ins.mnemonic() == Mnemonic::Call || ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::RAX)
                && ins.memory_base() == Register::RAX
        })
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or_else(|| "closure reads no API slot".to_owned())
}

fn modal_new_before(image: &Image, site: usize, on_close: usize, args: [Register; 4]) -> Result<usize, String> {
    let clears_on_close = |function: usize| {
        code(image, function, 0x100).is_ok_and(|body| {
            let body: Vec<Instruction> = body
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                .collect();
            body.first().is_some_and(|first| {
                first.mnemonic() == Mnemonic::Mov
                    && first.op0_register() == Register::RAX
                    && first.op1_register() == args[0]
            }) && body.iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && (ins.memory_base() == Register::RAX || ins.memory_base() == args[0])
                    && ins.memory_displacement64() as usize == on_close
                    && ins.op1_kind() == OpKind::Immediate32to64
                    && ins.immediate32to64() == 0
            })
        })
    };
    let start = image.function_start(site).ok_or("on_close call outside a function")?;
    direct_calls(image, start, site - start, false)?
        .into_iter()
        .rev()
        .find(|&callee| clears_on_close(callee))
        .ok_or_else(|| "no call before on_close clears it".to_owned())
}

// ASM: the call goes through the register the slot was loaded into, or through the CFG dispatch slot with the
// target in rax.
fn calls_through(between: &[Instruction], loaded: Register, call: &Instruction, abi: Abi) -> bool {
    let mut holding = Holding::new(loaded, abi);
    for ins in between {
        holding.step(ins);
    }
    match call.op0_kind() {
        OpKind::Register => holding.holds(call.op0_register()),
        OpKind::Memory => abi == Abi::Win64 && call.is_ip_rel_memory_operand() && holding.holds(Register::RAX),
        _ => false,
    }
}

fn open_slot(image: &Image, api: usize, wrapper: usize, args: [Register; 4]) -> Result<usize, String> {
    let (start, end) = image.function_bounds(wrapper).ok_or("wrapper has no unwind info")?;
    let body = code(image, start, (end - start).min(0x200))?;
    let getter = body
        .iter()
        .position(|ins| call_target(image, ins) == Some(api))
        .ok_or("getter call past the read window")?;
    let app = body[..getter]
        .iter()
        .rev()
        .find(|ins| {
            ins.op_count() > 0 && ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == args[0]
        })
        .filter(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Register)
        .ok_or("app not copied into the getter argument")?
        .op1_register();
    let rest: Vec<Instruction> = body[getter + 1..]
        .iter()
        .copied()
        .filter(|ins| ins.mnemonic() != Mnemonic::Nop)
        .collect();
    let slot = match rest[..] {
        [test, je, load, ..]
            if test.mnemonic() == Mnemonic::Test
                && test.op0_register() == Register::RAX
                && je.mnemonic() == Mnemonic::Je
                && load.mnemonic() == Mnemonic::Mov
                && load.op0_kind() == OpKind::Register
                && load.memory_base() == Register::RAX =>
        {
            load.memory_displacement64() as usize
        }
        _ => return Err("no slot load after the getter".to_owned()),
    };
    let length = rest
        .iter()
        .position(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_base() == args[2]
                && ins.memory_displacement64() == 0x30
                && ins.op1_kind() == OpKind::Immediate32to64
        })
        .ok_or("no AnyView type name length")?;
    let call = length
        + rest[length..]
            .iter()
            .position(|ins| ins.mnemonic() == Mnemonic::Call)
            .ok_or("no slot call after the AnyView")?;
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("view open wrapper"))?;
    if !calls_through(&rest[3..call], rest[2].op0_register(), &rest[call], abi) {
        return Err("call after the AnyView is not through the slot".to_owned());
    }
    let passed = rest[..call]
        .iter()
        .rev()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
        .find(|ins| {
            ins.op_count() > 0 && ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == args[3]
        })
        .ok_or("fourth argument not set since the last call")?;
    match passed.mnemonic() == Mnemonic::Mov && passed.op1_kind() == OpKind::Register && passed.op1_register() == app {
        true => Ok(slot),
        false => Err("fourth argument is not the app".to_owned()),
    }
}

fn hosted_type(image: &Image, path: &str) -> Result<Vec<usize>, String> {
    const CRATE_NAME: usize = 64;
    let found = image.find(format!("::hosted::{path}").as_bytes());
    if found.is_empty() {
        return Err(format!("hosted type {path} not found"));
    }
    Ok(found
        .into_iter()
        .flat_map(|at| {
            let before = image.read(at - CRATE_NAME, CRATE_NAME).unwrap_or_default();
            let name = before
                .iter()
                .rev()
                .take_while(|&&byte| byte.is_ascii_alphanumeric() || byte == b'_')
                .count();
            at - name..at
        })
        .collect())
}

fn code(image: &Image, start: usize, len: usize) -> Result<Vec<Instruction>, String> {
    Ok(image.instructions(start, len).ok_or("modal code outside image")?)
}

fn modals(image: &Image, settings_section: usize) -> Result<Modals, String> {
    let (args, _) = abi(image);
    // The settings section reads its user view entity, clones the view's
    // workspace handle and updates that view through update_entity.
    let (start, end) = image
        .function_bounds(settings_section)
        .ok_or("settings section has no unwind info")?;
    if start != settings_section {
        return Err(format!(
            "settings section {settings_section:#x} is not a function start"
        ));
    }
    let section = code(image, start, end - start)?;
    let calls: Vec<(usize, usize)> = section
        .iter()
        .enumerate()
        .filter(|(_, ins)| ins.mnemonic() == Mnemonic::Call)
        .filter_map(|(at, ins)| {
            Some((
                at,
                *direct_calls(image, ins.ip() as usize, ins.len(), false).ok()?.first()?,
            ))
        })
        .collect();
    let add = |ins: &Instruction| match ins.mnemonic() {
        Mnemonic::Add if ins.op0_register() == args[1] && ins.op1_kind() == OpKind::Immediate32to64 => {
            Some(ins.immediate32to64() as usize)
        }
        Mnemonic::Lea if ins.memory_base() == args[1] && ins.memory_index() == Register::None => {
            Some(ins.memory_displacement64() as usize)
        }
        _ => None,
    };
    let settings: Vec<usize> = calls
        .iter()
        .filter_map(|&(_, target)| {
            let body = code(image, target, 0x60).ok()?;
            let offset = body.iter().find_map(add)?;
            body.iter()
                .any(|ins| {
                    ins.mnemonic() == Mnemonic::Cmp
                        && ins.op0_kind() == OpKind::Memory
                        && ins.memory_displacement64() as usize == offset
                        && ins.op1_kind() == OpKind::Immediate8to32
                        && ins.immediate8to32() == 0
                })
                .then_some(offset)
        })
        .collect();
    let settings = choose(settings, Survivors::Agree, Ok).named("settings user view field")?;
    let handles: Vec<(usize, usize)> = calls
        .windows(2)
        .filter_map(|pair| {
            let body = code(image, pair[1].1, 13).ok()?;
            let [offset, jump, ..] = body.as_slice() else {
                return None;
            };
            (jump.mnemonic() == Mnemonic::Jmp).then_some((pair[0].1, add(offset)?))
        })
        .collect();
    let (read, workspace) = choose(handles, Survivors::Agree, Ok).named("settings workspace handle")?;
    let entity = entity_lookup(image, read, args).map(|lookup| EntityRead {
        read,
        workspace,
        lookup,
    });
    let updates: Vec<usize> = calls
        .iter()
        .filter(|&&(at, _)| {
            let moves = section[..at]
                .iter()
                .rev()
                .take_while(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.op0_kind() == OpKind::Register
                        && (ins.op1_kind() == OpKind::Register
                            || (ins.op1_kind() == OpKind::Memory
                                && matches!(ins.memory_base(), Register::RSP | Register::RBP)))
                        && ins.op0_register() != args[3]
                })
                .count();
            section[..at - moves].windows(2).last().is_some_and(|pair| {
                pair[0].mnemonic() == Mnemonic::Push
                    && pair[1].mnemonic() == Mnemonic::Pop
                    && pair[1].op0_register() == args[3]
            })
        })
        .map(|&(_, target)| target)
        .collect();
    let update = choose(updates, Survivors::Agree, Ok).named("settings update_entity")?;
    Ok(Modals {
        settings,
        entity,
        update,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ConfirmCall {
    builder: usize,
    api: usize,
    confirm: usize,
    body: usize,
    body_drop: Result<usize, BodyDropRefusal>,
}

impl ConfirmCall {
    fn api_fields(&self) -> (usize, usize, usize, usize) {
        let ConfirmCall {
            builder,
            api,
            confirm,
            body,
            body_drop: _,
        } = *self;
        (builder, api, confirm, body)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BodyDropRefusal {
    NoTailJump,
    Disagree { one: &'static str, other: &'static str },
}

impl BodyDropRefusal {
    fn describe(self) -> String {
        match self {
            BodyDropRefusal::NoTailJump => "confirm wrapper does not tail jump to a body drop".to_owned(),
            BodyDropRefusal::Disagree { one, other } => {
                format!("confirm dialogs {one} and {other} reach different body drops")
            }
        }
    }
}

const CONFIRM_BODIES: &[&str] = &[
    "RESET_VOICE_SETTINGS_BODY",
    "SWITCH_SUBSYSTEM_BODY",
    "USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
    "E2EE_CLEAR_VERIFICATION_CONFIRM_SUBTITLE",
];

const CONFIRM_TITLES: &[(usize, &[u8])] = &[(0, b"RESET_VOICE_AND_VIDEO_SETTINGS")];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum WalkRefusal {
    NoSite,
    NoOpener { site: usize },
    UnreadableOpener { at: usize },
    NoWrapper { opener: usize },
    UnreadableWrapper { wrapper: usize },
    NoGetter { wrapper: usize },
    IndirectGetter { wrapper: usize, call: usize },
    NoSlot { wrapper: usize, getter: usize },
    NoBodySize { wrapper: usize },
}

impl WalkRefusal {
    fn has_site(self) -> bool {
        match self {
            WalkRefusal::NoSite => false,
            WalkRefusal::NoOpener { .. }
            | WalkRefusal::UnreadableOpener { .. }
            | WalkRefusal::NoWrapper { .. }
            | WalkRefusal::UnreadableWrapper { .. }
            | WalkRefusal::NoGetter { .. }
            | WalkRefusal::IndirectGetter { .. }
            | WalkRefusal::NoSlot { .. }
            | WalkRefusal::NoBodySize { .. } => true,
        }
    }

    fn describe(self) -> String {
        match self {
            WalkRefusal::NoSite => "no lea of its intl record".to_owned(),
            WalkRefusal::NoOpener { site } => format!("no call after the record at {site:#x}"),
            WalkRefusal::UnreadableOpener { at } => format!("code at {at:#x} lies outside the image"),
            WalkRefusal::NoWrapper { opener } => {
                format!("opener {opener:#x} calls fewer than two functions, so no builder and wrapper")
            }
            WalkRefusal::UnreadableWrapper { wrapper } => format!("wrapper {wrapper:#x} lies outside the image"),
            WalkRefusal::NoGetter { wrapper } => format!("wrapper {wrapper:#x} calls no API getter"),
            WalkRefusal::IndirectGetter { wrapper, call } => {
                format!("wrapper {wrapper:#x} calls its API getter at {call:#x} through an unresolved slot")
            }
            WalkRefusal::NoSlot { wrapper, getter } => {
                format!("wrapper {wrapper:#x} reads no slot from what getter {getter:#x} returns")
            }
            WalkRefusal::NoBodySize { wrapper } => format!("wrapper {wrapper:#x} copies no body of a known size"),
        }
    }
}

const CONFIRM_BODY_MAX: usize = 0x100;
const APP_API_MAX: usize = 0x4000;

fn confirm_call(image: &Image) -> Result<Agreed, String> {
    let agreed = agree_on_confirm(CONFIRM_BODIES.iter().flat_map(|&body_key| {
        let sites = confirm_sites(image, body_key);
        let walked: Vec<_> = match sites.is_empty() {
            true => vec![(body_key, Err(WalkRefusal::NoSite))],
            false => sites
                .into_iter()
                .map(|(body_key, site)| (body_key, confirm_opener(image, site)))
                .collect(),
        };
        walked
    }))?;
    let call = &agreed.call;
    if call.confirm > APP_API_MAX {
        return Err(format!(
            "confirm slot {:#x} lies past the app API ({APP_API_MAX:#x})",
            call.confirm
        ));
    }
    if call.body > CONFIRM_BODY_MAX {
        return Err(format!(
            "confirm body is {:#x} bytes, more than the {CONFIRM_BODY_MAX:#x} it is built in",
            call.body
        ));
    }
    Ok(agreed)
}

#[derive(Debug, PartialEq)]
struct Agreed {
    call: ConfirmCall,
    dialogs: Vec<&'static str>,
    refused: Vec<(&'static str, WalkRefusal)>,
}

impl Agreed {
    fn line(&self) -> String {
        format!(
            "confirm modal API agreed by {} of {} confirm dialogs ({}){}",
            self.dialogs.len(),
            CONFIRM_BODIES.len(),
            self.dialogs.join(", "),
            refused_dialogs(&self.refused)
        )
    }
}

fn refused_dialogs(refused: &[(&'static str, WalkRefusal)]) -> String {
    match refused {
        [] => String::new(),
        refused => {
            let named: Vec<String> = refused
                .iter()
                .map(|(dialog, refusal)| format!("{dialog} ({})", refusal.describe()))
                .collect();
            format!(", refused: {}", named.join(", "))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Walked {
    call: ConfirmCall,
    opener: usize,
    wrapper: usize,
}

fn agree_on_confirm(
    found: impl IntoIterator<Item = (&'static str, Result<Walked, WalkRefusal>)>,
) -> Result<Agreed, String> {
    let (mut resolved, mut sites, mut refused) = (Vec::new(), 0, Vec::<(&'static str, WalkRefusal)>::new());
    for (dialog, call) in found {
        if call.as_ref().map_or_else(|refusal| refusal.has_site(), |_| true) {
            sites += 1;
        }
        match call {
            Ok(walked) => resolved.push((dialog, walked)),
            Err(reason) => match refused.iter_mut().find(|(other, _)| *other == dialog) {
                Some((_, furthest)) => *furthest = (*furthest).max(reason),
                None => refused.push((dialog, reason)),
            },
        }
    }
    refused.retain(|(dialog, _)| !resolved.iter().any(|(other, _)| other == dialog));
    let Some(&(first, Walked { mut call, .. })) = resolved.first() else {
        let sites = match sites {
            0 => "no confirm dialog has a site".to_owned(),
            1 => "1 site".to_owned(),
            sites => format!("{sites} sites"),
        };
        return Err(format!(
            "confirm modal API not found ({sites}){}",
            refused_dialogs(&refused)
        ));
    };
    if let Some(&(other, _)) = resolved
        .iter()
        .find(|(_, other)| other.call.api_fields() != call.api_fields())
    {
        return Err(format!(
            "confirm dialogs {first} and {other} disagree on the confirm modal API"
        ));
    }
    for (at, (one, walked)) in resolved.iter().enumerate() {
        for (other, shared) in resolved[at + 1..].iter().filter(|(other, _)| other != one) {
            let part = match (shared.opener == walked.opener, shared.wrapper == walked.wrapper) {
                (true, _) => format!("opener {:#x}", walked.opener),
                (false, true) => format!("wrapper {:#x}", walked.wrapper),
                (false, false) => continue,
            };
            return Err(format!(
                "confirm dialogs {one} and {other} walk through one {part}, so they count as one walk"
            ));
        }
    }
    let mut dialogs: Vec<&'static str> = resolved.iter().map(|&(dialog, _)| dialog).collect();
    dialogs.dedup();
    if let [only] = dialogs[..] {
        return Err(format!(
            "only one of {} confirm dialogs resolved ({only}){}",
            CONFIRM_BODIES.len(),
            refused_dialogs(&refused)
        ));
    }
    call.body_drop = match resolved.iter().find_map(|(_, walked)| walked.call.body_drop.err()) {
        Some(refusal) => Err(refusal),
        None => resolved
            .iter()
            .find_map(|&(one, walked)| {
                resolved
                    .iter()
                    .find(|(other, shared)| *other != one && shared.call.body_drop != walked.call.body_drop)
                    .map(|&(other, _)| BodyDropRefusal::Disagree { one, other })
            })
            .map_or(call.body_drop, Err),
    };
    Ok(Agreed { call, dialogs, refused })
}

fn confirm_sites(image: &Image, body_key: &'static str) -> Vec<(&'static str, usize)> {
    CONFIRM_TITLES
        .iter()
        .filter(|&&(dialog, _)| CONFIRM_BODIES.get(dialog) == Some(&body_key))
        .flat_map(|&(_, title)| image.string_refs(title))
        .chain(
            image
                .find(body_key.as_bytes())
                .into_iter()
                .flat_map(|at| image.pointer_refs(at))
                .filter(|&record| image.read(record + 8, 8) == Some(&body_key.len().to_le_bytes()[..]))
                .flat_map(|record| image.lea_refs(record)),
        )
        .map(|site| (body_key, site))
        .collect()
}

fn confirm_opener(image: &Image, site: usize) -> Result<Walked, WalkRefusal> {
    let mut furthest = WalkRefusal::NoOpener { site };
    for opener in direct_calls(image, site, 0x100, false).map_err(|_| WalkRefusal::UnreadableOpener { at: site })? {
        match confirm_wrapper(image, opener) {
            Ok(call) => return Ok(call),
            Err(refusal) => furthest = furthest.max(refusal),
        }
    }
    Err(furthest)
}

fn confirm_wrapper(image: &Image, opener: usize) -> Result<Walked, WalkRefusal> {
    let calls = direct_calls(image, opener, 0x80, false).map_err(|_| WalkRefusal::UnreadableOpener { at: opener })?;
    let [builder, wrapper, ..] = calls[..] else {
        return Err(WalkRefusal::NoWrapper { opener });
    };
    let wrapper_code = code(image, wrapper, 0x80).map_err(|_| WalkRefusal::UnreadableWrapper { wrapper })?;
    let at = wrapper_code
        .iter()
        .position(|ins| ins.mnemonic() == Mnemonic::Call)
        .ok_or(WalkRefusal::NoGetter { wrapper })?;
    let call = wrapper_code[at].ip() as usize;
    let api = call_target(image, &wrapper_code[at]).ok_or(WalkRefusal::IndirectGetter { wrapper, call })?;
    let rest = &wrapper_code[at + 1..];
    let confirm = rest
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Memory && ins.memory_base() == Register::RAX
        })
        .ok_or(WalkRefusal::NoSlot { wrapper, getter: api })?
        .memory_displacement64() as usize;
    let body = rest
        .windows(2)
        .find_map(|pair| match (pair[0].mnemonic(), pair[1].mnemonic()) {
            (Mnemonic::Push, Mnemonic::Pop) if pair[1].op0_register() == Register::RCX => {
                Some(pair[0].immediate8to64() as usize)
            }
            (Mnemonic::Mov, _)
                if pair[0].op0_register() == Register::ECX && pair[0].op1_kind() == OpKind::Immediate32 =>
            {
                Some(pair[0].immediate32() as usize)
            }
            _ => None,
        })
        .ok_or(WalkRefusal::NoBodySize { wrapper })?;
    Ok(Walked {
        call: ConfirmCall {
            builder,
            api,
            confirm,
            body,
            body_drop: tail_jump(image, wrapper, 0x200).map_err(|_| BodyDropRefusal::NoTailJump),
        },
        opener,
        wrapper,
    })
}

fn entity_lookup(image: &Image, read: usize, args: [Register; 4]) -> Result<EntityLookup, String> {
    let (_, end) = image
        .function_bounds(read)
        .ok_or_else(|| format!("entity read {read:#x} has no function bounds"))?;
    let read_code = image.decoder(read, end - read).ok_or("modal code outside image")?;
    let (call, entities) = app_entities(read_code, args).map_err(|err| format!("entity read {read:#x}: {err}"))?;
    let function = lookup_function(image, read, &call)?;
    Ok(EntityLookup { function, entities })
}

fn lookup_function(image: &Image, read: usize, call: &Instruction) -> Result<usize, String> {
    let function = call_target(image, call).ok_or_else(|| {
        format!(
            "entity read {read:#x}: the lookup call at {:#x} goes through an unresolved slot",
            call.ip()
        )
    })?;
    let code = image.code().ok_or("the image has no code section")?;
    if !(code.base..code.base + code.size).contains(&function) {
        return Err(format!(
            "entity read {read:#x}: the lookup call at {:#x} leaves the code",
            call.ip()
        ));
    }
    Ok(function)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Entity,
    App,
    AppPlus(usize),
    IdLow,
    IdHigh,
    Unknown,
}

fn app_entities(
    read: impl IntoIterator<Item = Instruction>,
    args: [Register; 4],
) -> Result<(Instruction, usize), &'static str> {
    let family = |register: Register| match register {
        wide if wide.is_gpr64() => Some(wide as usize - Register::RAX as usize),
        low if low.is_gpr32() => Some(low as usize - Register::EAX as usize),
        _ => None,
    };
    let mut held = [Held::Unknown; 16];
    let at = |held: &[Held; 16], register: Register| family(register).map_or(Held::Unknown, |index| held[index]);
    for (register, value) in [(args[0], Held::Entity), (args[1], Held::App)] {
        if let Some(index) = family(register) {
            held[index] = value;
        }
    }
    for ins in read {
        let to = ins.op0_register();
        let value = match (ins.mnemonic(), ins.op0_kind(), ins.op1_kind()) {
            (Mnemonic::Call, ..) => {
                let got = args[0] == Register::RDI && ins.is_ip_rel_memory_operand();
                if ins.op0_kind() != OpKind::NearBranch64 && !got {
                    return Err("the first call is not a direct near call");
                }
                let Held::AppPlus(entities) = at(&held, args[0]) else {
                    return Err("the first argument is not the app plus an offset");
                };
                if entities >= ENTITY_MAP_MAX {
                    return Err("the entity map offset is not below the map limit");
                }
                if at(&held, args[1]) != Held::IdLow {
                    return Err("the second argument is not the entity's low id word");
                }
                if at(&held, args[2]) != Held::IdHigh {
                    return Err("the third argument is not the entity's high id word");
                }
                return Ok((ins, entities));
            }
            (Mnemonic::Endbr64, ..) => continue,
            (Mnemonic::Push, OpKind::Register, _) if to.is_gpr64() => continue,
            (Mnemonic::Sub, OpKind::Register, OpKind::Immediate8to64 | OpKind::Immediate32to64)
                if to == Register::RSP =>
            {
                continue
            }
            (Mnemonic::Mov, OpKind::Memory, OpKind::Register)
                if ins.memory_base() == Register::RSP
                    && ins.memory_index() == Register::None
                    && ins.segment_prefix() == Register::None
                    && ins.op1_register().is_gpr64() =>
            {
                continue
            }
            (Mnemonic::Mov, OpKind::Register, OpKind::Register) => {
                let source = ins.op1_register();
                let from = at(&held, source);
                if to.is_gpr64() && source.is_gpr64() {
                    from
                } else if !(to.is_gpr32() && source.is_gpr32()) {
                    return Err("a register move before the call is narrower than 32 bits");
                } else if matches!(from, Held::IdLow | Held::IdHigh) {
                    from
                } else {
                    Held::Unknown
                }
            }
            (Mnemonic::Mov, OpKind::Register, OpKind::Memory) => {
                if !to.is_gpr32() {
                    return Err("a load before the call is not a 32-bit read");
                }
                if ins.memory_index() != Register::None
                    || ins.segment_prefix() != Register::None
                    || !ins.memory_base().is_gpr64()
                    || at(&held, ins.memory_base()) != Held::Entity
                {
                    return Err("a load before the call reads from somewhere other than the entity");
                }
                match ins.memory_displacement64() {
                    0 => Held::IdLow,
                    4 => Held::IdHigh,
                    _ => return Err("a load before the call reads an entity field other than the id words"),
                }
            }
            (Mnemonic::Lea, OpKind::Register, _) if to.is_gpr64() => match (ins.memory_index(), ins.memory_base()) {
                (Register::None, Register::RSP) => Held::Unknown,
                (Register::None, base) if base.is_gpr64() && at(&held, base) == Held::App => {
                    Held::AppPlus(ins.memory_displacement64() as usize)
                }
                _ => return Err("a lea before the call reads from somewhere other than the app or the stack"),
            },
            _ => {
                return Err("an instruction other than a push, a stack reservation or spill, a register move, an id load or a lea from the app or the stack sits before the call")
            }
        };
        match family(to) {
            Some(index) if Some(index) == family(Register::RSP) => {
                return Err("the stack pointer is written other than by a push or a stack reservation")
            }
            Some(index) if Some(index) == family(args[3]) => {
                return Err("an argument register past the third is written before the call")
            }
            Some(index) => held[index] = value,
            None => {}
        }
    }
    Err("no call before the function ends")
}

fn confirm_body(image: &Image, call: &ConfirmCall) -> Result<Confirm, String> {
    let labels = 4 * size_of::<SharedString>();
    match call.body {
        body if body == labels + 8 => confirm_labels(image, call, labels),
        CONFIRM_RECORDS_BODY => confirm_records(image, call),
        body => Err(format!(
            "confirm body is 0x{body:x} bytes, expected 0x{:x} for SharedString labels or 0x{CONFIRM_RECORDS_BODY:x} for intl records",
            labels + 8
        )),
    }
}

fn confirm_labels(image: &Image, call: &ConfirmCall, labels: usize) -> Result<Confirm, String> {
    let builder_code = code(image, call.builder, 0x100)?;
    let at = builder_code
        .iter()
        .position(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.op1_kind() == OpKind::Immediate8
                && ins.immediate8() == 2
        })
        .ok_or("confirm body variant missing")?;
    let variant = builder_code[at].memory_displacement64() as usize;
    // The cancel label is the last SharedString field before the variant byte.
    let cancel = builder_code[..at]
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Movups
                && ins.op0_kind() == OpKind::Memory
                && (ins.memory_displacement64() as usize) < variant
        })
        .map(|ins| ins.memory_displacement64() as usize)
        .max()
        .ok_or("confirm body cancel missing")?;
    if cancel + size_of::<SharedString>() != variant || variant != labels {
        return Err("confirm modal layout changed".to_owned());
    }
    Ok(Confirm::Labels { cancel, variant })
}

fn tail_jump(image: &Image, function: usize, len: usize) -> Result<usize, String> {
    let (start, end) = image.function_bounds(function).unwrap_or((function, function + len));
    code(image, function, (end - function).min(len))?
        .into_iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Jmp && ins.op0_kind() == OpKind::NearBranch64)
        .map(|ins| ins.near_branch_target() as usize)
        .rfind(|target| !(start..end).contains(target))
        .ok_or_else(|| format!("no tail jump in {function:#x}"))
}

// ASM: the body is Option<Message> at 0, three Messages, then the variant byte. The wrapper drops a body it cannot open with a tail jump to the body drop, which drops each Message, then tail jumps to the Option drop.
fn confirm_records(image: &Image, call: &ConfirmCall) -> Result<Confirm, String> {
    let body_drop = call.body_drop.map_err(BodyDropRefusal::describe)?;
    let (args, _) = abi(image);
    let variant = CONFIRM_RECORDS_BODY - 8;
    let heap = |ins: &Instruction| {
        ins.op0_kind() == OpKind::Memory
            && ins.memory_index() == Register::None
            && !matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP)
    };
    let builder: Vec<_> = code(image, call.builder, 0x200)?
        .into_iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
        .collect();
    let some = builder.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Mov
            && heap(ins)
            && ins.memory_displacement64() == 0
            && ins.memory_size() == MemorySize::UInt64
            && ins.op1_kind() == OpKind::Immediate32to64
            && ins.immediate32to64() == 1
    });
    let style = builder.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Mov
            && heap(ins)
            && ins.memory_displacement64() as usize == variant
            && ins.op1_kind() == OpKind::Immediate8
            && ins.immediate8() == 2
    });
    if !some || !style {
        return Err("confirm builder does not set a cancel and the variant".to_owned());
    }
    // On Linux the maker is called through its GOT slot, or a register loaded from it.
    let mut makers: Vec<usize> = builder
        .iter()
        .enumerate()
        .filter(|(_, ins)| ins.mnemonic() == Mnemonic::Call)
        .filter_map(|(at, ins)| match ins.op0_kind() {
            OpKind::Register => builder[..at]
                .iter()
                .rfind(|load| load.mnemonic() == Mnemonic::Mov && load.op0_register() == ins.op0_register())
                .filter(|load| load.is_ip_rel_memory_operand())
                .and_then(|load| image.read_usize(load.ip_rel_memory_address() as usize)),
            _ => call_target(image, ins),
        })
        .collect();
    let calls = makers.len();
    makers.dedup();
    let [maker] = makers[..] else {
        return Err(format!(
            "confirm builder calls {calls} functions, expected one Message maker four times"
        ));
    };
    let reads_hash = code(image, maker, 0x60)?.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Mov
            && ins.op1_kind() == OpKind::Memory
            && ins.memory_size() == MemorySize::UInt64
            && ins.memory_displacement64() as usize == size_of::<IntlRecord>() - 8
            && !matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP)
    });
    if calls != 4 || !reads_hash {
        return Err("confirm Message maker does not take an intl record".to_owned());
    }
    let (_, drop_end) = image
        .function_at(body_drop)
        .ok_or("confirm body drop has no unwind info")?;
    let cancel_drop = tail_jump(image, body_drop, 0x80)?;
    // Linux keeps the landing pads after the tail jump.
    let drop_code: Vec<_> = code(image, body_drop, drop_end - body_drop)?
        .into_iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Jmp || ins.near_branch_target() as usize != cancel_drop)
        .collect();
    let mut fields = Vec::new();
    let mut message_drop = None;
    for pair in drop_code.windows(2) {
        let [set, call] = pair else { continue };
        if call.mnemonic() != Mnemonic::Call || call.op0_kind() != OpKind::NearBranch64 {
            continue;
        }
        let field = match set.mnemonic() {
            Mnemonic::Add if set.op0_register() == args[0] => set.immediate32to64() as usize,
            Mnemonic::Lea if set.op0_register() == args[0] => set.memory_displacement64() as usize,
            _ => return Err(format!("confirm body drop at {:#x} has an unknown call", call.ip())),
        };
        if *message_drop.get_or_insert(call.near_branch_target()) != call.near_branch_target() {
            return Err("confirm body drop calls two drops".to_owned());
        }
        fields.push(field);
    }
    let message_drop = message_drop.ok_or("confirm body drop calls nothing")? as usize;
    let option = match code(image, cancel_drop, 0x10)?.as_slice() {
        [test, skip, step, jmp, ..]
            if test.mnemonic() == Mnemonic::Cmp
                && test.memory_base() == args[0]
                && test.memory_displacement64() == 0
                && test.memory_size() == MemorySize::UInt8
                && test.immediate8() == 0
                && skip.mnemonic() == Mnemonic::Je
                && step.mnemonic() == Mnemonic::Add
                && step.op0_register() == args[0]
                && jmp.mnemonic() == Mnemonic::Jmp
                && jmp.near_branch_target() as usize == message_drop =>
        {
            step.immediate32to64() as usize
        }
        _ => return Err(format!("{cancel_drop:#x} is not the cancel Option drop")),
    };
    let message = fields.first().map_or(0, |first| first - option);
    if option != 8
        || fields != [option + message, option + 2 * message, option + 3 * message]
        || option + 4 * message != variant
    {
        return Err(format!("confirm body fields {fields:x?} with the cancel at 0x{option:x} do not fit 0x{CONFIRM_RECORDS_BODY:x} bytes"));
    }
    Ok(Confirm::Records { cancel_drop })
}

const NO_APP_API: &str = "the app API getter is missing, only the confirm walk finds it";
const NO_ENTITY_LOOKUP: &str = "the entity lookup is missing";

trait FeatureLocators {
    fn confirm_layout(&self, call: &ConfirmCall) -> Result<Confirm, String>;
    fn scope(&self) -> Result<usize, String>;
    fn avatars(&self) -> Result<Avatars, String>;
    fn tooltip(&self) -> Result<Tooltip, String>;
    fn inputs(&self, lookup: EntityLookup) -> Result<Inputs, String>;
    fn placeholder(&self, inputs: &Inputs) -> Result<usize, String>;
    fn callers(&self, api: AppApi) -> Vec<usize>;
    fn profile(&self, api: AppApi, api_callers: &[usize]) -> Result<Profile, String>;
    fn views(&self, api: AppApi, api_callers: &[usize]) -> Result<Views, String>;
}

struct InImage<'a>(&'a Image);

impl FeatureLocators for InImage<'_> {
    fn confirm_layout(&self, call: &ConfirmCall) -> Result<Confirm, String> {
        confirm_body(self.0, call)
    }

    fn scope(&self) -> Result<usize, String> {
        prepare_scope(self.0)
    }

    fn avatars(&self) -> Result<Avatars, String> {
        prepare_avatars(self.0)
    }

    fn tooltip(&self) -> Result<Tooltip, String> {
        prepare_tooltip(self.0)
    }

    fn inputs(&self, lookup: EntityLookup) -> Result<Inputs, String> {
        prepare_inputs(self.0, lookup)
    }

    fn placeholder(&self, inputs: &Inputs) -> Result<usize, String> {
        prepare_placeholder(self.0, inputs)
    }

    fn callers(&self, api: AppApi) -> Vec<usize> {
        self.0.callers(api.0)
    }

    fn profile(&self, api: AppApi, api_callers: &[usize]) -> Result<Profile, String> {
        prepare_profile(self.0, api, api_callers)
    }

    fn views(&self, api: AppApi, api_callers: &[usize]) -> Result<Views, String> {
        let basics = BASICS.get().ok_or("GPUI builders not located")?;
        prepare_views(self.0, api, api_callers, basics.into_any)
    }
}

struct Features {
    confirm: Result<ConfirmModal, String>,
    scope: Result<usize, String>,
    avatars: Result<Avatars, String>,
    tooltip: Result<Tooltip, String>,
    inputs: Result<(Inputs, Result<usize, String>), String>,
    profile: Result<Profile, String>,
    views: Result<Views, String>,
}

fn features(
    locate: &impl FeatureLocators,
    entity: &Result<EntityRead, String>,
    confirm: Result<ConfirmCall, String>,
) -> Features {
    let api = confirm
        .as_ref()
        .map(|call| AppApi(call.api))
        .map_err(|_| NO_APP_API.to_owned());
    let api_callers = api.as_ref().map_or_else(|_| Vec::new(), |&api| locate.callers(api));
    Features {
        confirm: confirm.and_then(|call| {
            Ok(ConfirmModal {
                api: AppApi(call.api),
                slot: call.confirm,
                builder: call.builder,
                layout: locate.confirm_layout(&call)?,
            })
        }),
        scope: locate.scope(),
        avatars: locate.avatars(),
        tooltip: locate.tooltip(),
        inputs: entity
            .as_ref()
            .map_err(|_| NO_ENTITY_LOOKUP.to_owned())
            .and_then(|entity| locate.inputs(entity.lookup))
            .map(|inputs| {
                let placeholder = locate.placeholder(&inputs);
                (inputs, placeholder)
            }),
        profile: api.clone().and_then(|api| locate.profile(api, &api_callers)),
        views: api.and_then(|api| locate.views(api, &api_callers)),
    }
}

pub fn prepare_modals(image: &Image, settings_section: usize) -> Result<(), String> {
    let modals = modals(image, settings_section)?;
    if let Err(err) = &modals.entity {
        crate::log(&format!("settings: {err}, so {NEEDS_ENTITY_READ} are off"));
    }
    let confirm = confirm_call(image).map(|agreed| {
        crate::log(&format!("settings: {}", agreed.line()));
        agreed.call
    });
    let found = features(&InImage(image), &modals.entity, confirm);
    keep(&CONFIRM, found.confirm, "confirm and info modals unavailable");
    keep(&SCOPE, found.scope, "account scope unavailable");
    keep(&AVATARS, found.avatars, "native avatars unavailable");
    keep(&PROFILE, found.profile, "profiles unavailable");
    keep(&TOOLTIP, found.tooltip, "tooltips unavailable");
    match found.inputs {
        Ok((inputs, placeholder)) => {
            keep(&PLACEHOLDER, placeholder, "input placeholders unavailable");
            let _ = INPUTS.set(inputs);
        }
        Err(err) if modals.entity.is_ok() => crate::log(&format!("settings: text inputs unavailable: {err}")),
        Err(_) => {}
    }
    keep(&VIEWS, found.views, "view modals unavailable");
    keep(
        &SIZE_FIELD,
        modal_into_any(image, abi(image).1).and_then(|(_, modal_size)| size_field(image, modal_size)),
        "plugin modals keep the default width",
    );
    MODALS.set(modals).map_err(|_| "modals already prepared".to_owned())
}

const NEEDS_ENTITY_READ: &str =
    "the plugin info and settings modals with the native avatars and profile opening inside them, and every text input";

fn entity_read() -> Option<&'static EntityRead> {
    MODALS.get()?.entity.as_ref().ok()
}

// For a settings page that uses text inputs, like our modal does.
pub fn with_window<R>(app: *mut c_void, window: *mut c_void, render: impl FnOnce() -> R) -> R {
    super::scoped(
        &[(&RENDER_APP, app as usize), (&RENDER_WINDOW, window as usize)],
        render,
    )
}

pub fn remember_workspace(view: *const u8, app: *mut c_void) {
    let Some((settings, Ok(entity_read))) = MODALS.get().map(|modals| (modals.settings, &modals.entity)) else {
        return;
    };
    // SAFETY: the settings section reads this entity field and its workspace handle the same way.
    unsafe {
        let entity = view.add(settings);
        if entity.cast::<u32>().read_unaligned() == 0 {
            return;
        }
        let read: extern "C" fn(*const u8, *mut c_void) -> *const u8 = transmute(entity_read.read);
        let handle = read(entity, app).add(entity_read.workspace);
        WORKSPACE.store(handle.cast::<u64>().read_unaligned(), Ordering::Relaxed);
        *lock(&WEAK) = handle.cast::<[u8; 0x20]>().read_unaligned();
    }
}

impl Gpui {
    // Phoenix's own avatar for a user it has cached, at a Mana size index (1 = 20px).
    // Only inside our modal's render, which provides the app.
    pub fn native_avatar(&self, user: UserId, name: &'static str, size: u8) -> Option<Div> {
        let built = self.build_native_avatar(user, name, size);
        let outcome = built.as_ref().map_or_else(|&outcome| outcome, |_| AvatarOutcome::Built);
        let bit = 1u8 << outcome as u8;
        if AVATAR_OUTCOMES.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
            crate::log(&format!("settings: native avatar for {user} {}", outcome.describe()));
        }
        built.ok()
    }

    fn build_native_avatar(&self, user: UserId, name: &'static str, size: u8) -> Result<Div, AvatarOutcome> {
        #[repr(C)]
        struct Options {
            px: u32,
            scale: f32,
            flags: u16,
        }
        let avatars = AVATARS.get().ok_or(AvatarOutcome::Unprepared)?;
        let &scope = SCOPE.get().ok_or(AvatarOutcome::NoScope)?;
        let (app, id) = (RENDER_APP.load(Ordering::Relaxed), WORKSPACE.load(Ordering::Relaxed));
        if app == 0 || id == 0 {
            return Err(AvatarOutcome::OutsideRender);
        }
        let mut element = [0u64; 4];
        // SAFETY: the same calls Phoenix's user avatar helper makes, on our buffers. The
        // URL String comes from Phoenix and image_from_string consumes it.
        unsafe {
            let mut key = [0u64; 2];
            eq_call_pair(&[app as u64, id], scope, &mut key);
            let session: extern "C" fn(u64, u64, usize) -> usize = transmute(avatars.session);
            let entry = session(key[0], key[1], app);
            if entry == 0 {
                return Err(AvatarOutcome::NoSession);
            }
            let mut url = [0u64; 3];
            let options = Options {
                px: 80,
                scale: 1.0,
                flags: 0,
            };
            let avatar_url: extern "C" fn(*mut u64, u64, u64, u64, usize, *const Options) = transmute(avatars.url);
            avatar_url(url.as_mut_ptr(), user.get(), 0, 0, entry + 0x20, &options);
            if url[0] == u64::MAX {
                return Err(AvatarOutcome::NotCached);
            }
            let image: extern "C" fn(*mut u64) -> usize = transmute(avatars.image);
            let flag: extern "C" fn(usize, u8) -> usize = transmute(avatars.image_flag);
            let source = flag(image(url.as_mut_ptr()), 1);
            let (mut avatar, mut built) = (AvatarBuffer([0; 0x200]), AvatarBuffer([0; 0x200]));
            let new: extern "C" fn(*mut u8, *const u8, usize) = transmute(avatars.new);
            new(avatar.0.as_mut_ptr(), name.as_ptr(), name.len());
            avatar.0[avatars.size] = size;
            let set_source: extern "C" fn(*mut u8, *mut u8, usize) = transmute(avatars.source);
            set_source(built.0.as_mut_ptr(), avatar.0.as_mut_ptr(), source);
            let into_any: extern "C" fn(*mut u64, *mut u8) = transmute(avatars.into_any);
            into_any(element.as_mut_ptr(), built.0.as_mut_ptr());
        }
        let mut div = self.div();
        // SAFETY: into_any just built the AnyElement in element, and the Div takes it over.
        unsafe { self.push_element(&mut div, &mut element) };
        Ok(div)
    }

    // A Mana text input showing value, or placeholder while empty. edited gets the text
    // after each change the user makes. Only inside our modal's render, which provides
    // the app and window.
    pub fn text_input(
        &self,
        parent: impl FnOnce() -> Div,
        id: &'static str,
        value: &str,
        placeholder: &str,
        edited: fn(&'static str, &str),
    ) -> Option<Div> {
        let inputs = INPUTS.get()?;
        let (app, window) = (
            RENDER_APP.load(Ordering::Relaxed),
            RENDER_WINDOW.load(Ordering::Relaxed),
        );
        if app == 0 || window == 0 {
            return None;
        }
        let mut fields = lock(&FIELDS);
        let mut changed = None;
        let mut out = Div::EMPTY;
        // SAFETY: the calls Discord's text input story makes, with the value set right
        // after the FieldState is inserted. FieldState::new defers moving the value into
        // its editor, so it still shows. Nothing leases the entity during our render. The
        // FieldState and TextInput writes fit InputBuffer because prepare_inputs refuses a
        // field_size or TextInput size above its 0x400 bytes.
        unsafe {
            let lookup: extern "C" fn(usize, u32, u32) -> *mut u8 = transmute(inputs.lookup.function);
            let state = |handle: &[u8; 0x20]| {
                let [generation, slot] = [0, 4].map(|at| u32::from_le_bytes(handle[at..at + 4].try_into().unwrap()));
                lookup(app + inputs.lookup.entities, generation, slot)
            };
            if let Some(field) = fields.get_mut(id) {
                let state = state(&field.handle);
                if state.is_null() {
                    return None;
                }
                // SharedString: inline below tag 0x18, then &'static str, then Arc<str>.
                let at = state.add(inputs.value_at);
                let (ptr, len) = (
                    at.add(8).cast::<*const u8>().read_unaligned(),
                    at.add(0x10).cast::<usize>().read_unaligned(),
                );
                let (ptr, len) = match *at {
                    tag @ 0..0x18 => (at.add(1).cast_const(), usize::from(tag)),
                    0x18 => (ptr, len),
                    0x19 => (ptr.add(0x10), len),
                    _ => return None,
                };
                let text = String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned();
                if text != field.text {
                    field.text = text.clone();
                    field.value = None;
                    changed = Some(text);
                } else if field.text == value {
                    field.value = Some(text);
                } else if field.value.get_or_insert_with(|| value.to_owned()).as_str() != value {
                    // Changed elsewhere, like Reset. The editor only takes a value when created.
                    fields.remove(id);
                }
            }
            if !fields.contains_key(id) {
                let mut handle = [0u8; 0x20];
                let new: extern "C" fn(*mut u8, usize, usize) = transmute(inputs.field_new);
                new(handle.as_mut_ptr(), app, window);
                let state = state(&handle);
                if state.is_null() {
                    return None;
                }
                let mut moved = InputBuffer([0; 0x400]);
                let set: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(inputs.field_value);
                set(moved.0.as_mut_ptr(), state, value.as_ptr(), value.len());
                std::ptr::copy_nonoverlapping(moved.0.as_ptr(), state, inputs.field_size);
                if let Some(&setter) = PLACEHOLDER.get().filter(|_| !placeholder.is_empty()) {
                    let set: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(setter);
                    set(moved.0.as_mut_ptr(), state, placeholder.as_ptr(), placeholder.len());
                    std::ptr::copy_nonoverlapping(moved.0.as_ptr(), state, inputs.field_size);
                }
                fields.insert(
                    id,
                    Field {
                        handle,
                        text: value.to_owned(),
                        value: Some(value.to_owned()),
                    },
                );
            }
            let mut input = InputBuffer([0; 0x400]);
            let new: extern "C" fn(*mut u8, *const [u8; 0x20]) = transmute(inputs.input_new);
            new(input.0.as_mut_ptr(), &fields[id].handle);
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(inputs.input_child);
            child(out.0.as_mut_ptr(), parent().0.as_mut_ptr(), input.0.as_mut_ptr());
        }
        drop(fields);
        if let Some(text) = changed {
            edited(id, &text);
        }
        Some(out)
    }

    // Shows the user's name as a tooltip and opens their profile on click.
    pub fn profile_button(
        &self,
        parent: impl FnOnce() -> Div,
        id: &'static str,
        text: &'static str,
        user: UserId,
    ) -> Option<Div> {
        PROFILE.get()?;
        let &Tooltip {
            text: tooltip,
            position,
        } = TOOLTIP.get()?;
        let builders = &CONTROLS.get().unwrap().builders;
        if tooltip + size_of::<SharedString>() > builders.button_size || position >= builders.button_size {
            return None;
        }
        let click = Some(([user.get() as usize, 0, 0], &PROFILE_CALLBACK));
        Some(self.native_button(
            parent(),
            id,
            "\u{2003}",
            Variant::DangerSecondary,
            Size::Sm,
            click,
            |button| {
                // SAFETY: on a fresh button both tooltip fields are None, so writing them drops nothing.
                // The offsets were checked against the button size.
                unsafe {
                    button
                        .0
                        .as_mut_ptr()
                        .add(tooltip)
                        .cast::<SharedString>()
                        .write_unaligned(SharedString::new(text));
                }
                button.0[position] = 0;
            },
        ))
    }

    // Opens Phoenix's modal with content(name) as its body.
    pub fn modal_button(
        &self,
        parent: impl FnOnce() -> Div,
        id: &'static str,
        name: &'static str,
        content: Content,
    ) -> Option<Div> {
        VIEWS.get()?;
        entity_read()?;
        let click = Some((StrAction::words(content as usize, name), &VIEW_CALLBACK));
        Some(self.native_button(
            parent(),
            id,
            "\u{2003}",
            Variant::DangerSecondary,
            Size::Sm,
            click,
            |_| {},
        ))
    }

    // A button that asks with Phoenix's confirm modal before running ask.action.
    // Needs remember_workspace on this page.
    #[allow(clippy::too_many_arguments)]
    pub fn confirm_button(
        &self,
        parent: impl FnOnce() -> Div,
        label: &'static str,
        variant: Variant,
        size: Size,
        icon: Option<&'static str>,
        disabled: bool,
        ask: &'static Ask,
    ) -> Option<Div> {
        CONFIRM.get()?;
        entity_read()?;
        let action = [ask as *const Ask as usize, 0, 0];
        Some(self.any_button_with(
            parent(),
            label,
            label,
            variant,
            size,
            false,
            icon,
            disabled,
            action,
            &ASK_CALLBACK,
        ))
    }

    pub fn info_button(
        &self,
        parent: impl FnOnce() -> Div,
        id: &'static str,
        name: &'static str,
        content: fn(&'static str) -> (&'static str, &'static str),
    ) -> Option<Div> {
        CONFIRM.get()?;
        entity_read()?;
        let click = Some((StrAction::words(content as usize, name), &INFO_CALLBACK));
        Some(self.native_button(
            parent(),
            id,
            "\u{2003}",
            Variant::DangerSecondary,
            Size::Sm,
            click,
            |_| {},
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::decoded;
    use crate::utils::pins::{Index, Offset, Pins, Size};

    fn refused(variable: &str, what: &str, refusal: String) -> ! {
        panic!("{variable}: {what}: {refusal}")
    }

    fn section(variable: &str, image: &Image) -> Modals {
        let settings = image.function_start(anchor(image, b"set-devmode").unwrap()).unwrap();
        modals(image, settings).unwrap_or_else(|refusal| refused(variable, "settings section", refusal))
    }

    fn entity(variable: &str, image: &Image) -> EntityRead {
        section(variable, image)
            .entity
            .unwrap_or_else(|refusal| refused(variable, "entity read", refusal))
    }

    fn app_api(variable: &str, what: &str, image: &Image) -> AppApi {
        confirm_call(image)
            .map(|agreed| AppApi(agreed.call.api))
            .unwrap_or_else(|refusal| refused(variable, what, format!("{NO_APP_API} ({refusal})")))
    }

    fn locates_the_settings_section_parts(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let m = section(variable, &image);
        let mut pins = Pins::open(&image, "modal.functions.section");
        pins.pin("settings_offset", Offset(m.settings));
        pins.address("update", m.update);
        let entity = m
            .entity
            .unwrap_or_else(|refusal| refused(variable, "entity read", refusal));
        let mut pins = Pins::open(&image, "modal.functions.entity");
        pins.address("read", entity.read);
        pins.address("lookup", entity.lookup.function);
        pins.pin("entities_offset", Offset(entity.lookup.entities));
        pins.pin("workspace_offset", Offset(entity.workspace));
    }

    fn locates_the_confirm_modal(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let agreed = confirm_call(&image).unwrap_or_else(|refusal| refused(variable, "confirm", refusal));
        let call = agreed.call;
        let mut pins = Pins::open(&image, "modal.functions.confirm");
        pins.address("api", call.api);
        pins.pin("confirm_offset", Offset(call.confirm));
        pins.address("builder", call.builder);
        pins.pin("body_offset", Offset(call.body));
        pins.list(
            "agreeing_dialogs",
            agreed.dialogs.iter().map(|dialog| {
                Index(
                    CONFIRM_BODIES
                        .iter()
                        .position(|body| body == dialog)
                        .expect("an agreeing dialog from CONFIRM_BODIES"),
                )
            }),
        );
        let mut pins = Pins::open(&image, "modal.functions.confirm_body");
        match confirm_body(&image, &call).unwrap_or_else(|refusal| refused(variable, "confirm body", refusal)) {
            Confirm::Records { cancel_drop } => pins.address("cancel_drop", cancel_drop),
            Confirm::Labels { cancel, variant } => {
                pins.pin("cancel_offset", Offset(cancel));
                pins.pin("variant_offset", Offset(variant));
            }
        }
    }

    fn locates_the_account_scope(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let scope = prepare_scope(&image).unwrap_or_else(|refusal| refused(variable, "scope", refusal));
        Pins::open(&image, "modal.functions.scope").address("host_key", scope);
    }

    fn locates_the_native_avatars(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let a = prepare_avatars(&image).unwrap_or_else(|refusal| refused(variable, "avatars", refusal));
        let mut pins = Pins::open(&image, "modal.functions.avatars");
        pins.address("session", a.session);
        pins.address("url", a.url);
        pins.address("image", a.image);
        pins.address("image_flag", a.image_flag);
        pins.address("new", a.new);
        pins.address("source", a.source);
        pins.address("into_any", a.into_any);
        pins.pin("size_index_offset", Offset(a.size));
    }

    fn locates_the_tooltip_fields(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let Tooltip { text, position } =
            prepare_tooltip(&image).unwrap_or_else(|refusal| refused(variable, "tooltip", refusal));
        let mut pins = Pins::open(&image, "modal.functions.tooltip");
        pins.pin("text_offset", Offset(text));
        pins.pin("position_offset", Offset(position));
    }

    fn locates_the_text_inputs(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let lookup = entity(variable, &image).lookup;
        let i = prepare_inputs(&image, lookup).unwrap_or_else(|refusal| refused(variable, "inputs", refusal));
        let mut pins = Pins::open(&image, "modal.functions.inputs");
        pins.address("lookup", i.lookup.function);
        pins.address("field_new", i.field_new);
        pins.address("field_value", i.field_value);
        pins.address("input_new", i.input_new);
        pins.address("input_child", i.input_child);
        pins.pin("value_offset", Offset(i.value_at));
        pins.pin("field_size", Size(i.field_size));
        pins.pin("input_size", Size(text_input_size(&image, i.input_child).unwrap()));
        let setter =
            prepare_placeholder(&image, &i).unwrap_or_else(|refusal| refused(variable, "placeholder", refusal));
        Pins::open(&image, "modal.placeholder").address("setter", setter);
    }

    fn locates_the_profile_opener(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let api = app_api(variable, "profile", &image);
        let p = prepare_profile(&image, api, &image.callers(api.0))
            .unwrap_or_else(|refusal| refused(variable, "profile", refusal));
        let mut pins = Pins::open(&image, "modal.functions.profile");
        pins.pin("slot_offset", Offset(p.slot));
        pins.address("context", p.context);
        pins.pin("flag_offset", Offset(p.flag));
        pins.address("wrapper", p.wrapper);
        pins.address("drop", profile_drop(&p).unwrap());
    }

    fn locates_the_view_modal(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let api = app_api(variable, "views", &image);
        let basics = super::super::locate::basics(&image, anchor(&image, b"set-devmode").unwrap()).unwrap();
        let v = prepare_views(&image, api, &image.callers(api.0), basics.into_any)
            .unwrap_or_else(|refusal| refused(variable, "views", refusal));
        let mut pins = Pins::open(&image, "modal.functions.views");
        pins.pin("open_offset", Offset(v.open));
        pins.pin("close_offset", Offset(v.close));
        pins.address("upgrade", v.upgrade);
        pins.address("modal_new", v.modal_new);
        pins.address("modal_child", v.modal_child);
        pins.address("modal_any", v.modal_any);
        let (_, modal_size) = modal_into_any(&image, abi(&image).1).unwrap();
        pins.pin("modal_size", Size(modal_size));
        pins.pin("on_close_offset", Offset(v.on_close));
        pins.pin(
            "size_offset",
            Offset(size_field(&image, modal_size).unwrap_or_else(|refusal| refused(variable, "size", refusal))),
        );
    }

    #[test]
    fn an_info_records_body_has_no_cancel_and_the_neutral_style() {
        let mut body = [0x5a; 0x100];
        body[..8].copy_from_slice(&1u64.to_le_bytes());
        body[0xe8] = 2;
        info_records(&mut body);
        let mut expected = [0x5a; 0x100];
        expected[..8].fill(0);
        expected[0xe8] = 0;
        assert_eq!(body, expected);
    }

    #[test]
    fn hides_the_settings_button_without_an_entity_read() {
        fn content(_: &Gpui, _: &'static str) -> Div {
            Div::EMPTY
        }
        VIEWS.get_or_init(|| Views {
            api: AppApi(0),
            open: 0,
            close: 0,
            upgrade: 0,
            modal_new: 0,
            modal_child: 0,
            modal_any: 0,
            on_close: 0,
        });
        modals_without_an_entity_read();
        assert!(Gpui
            .modal_button(|| Div::EMPTY, "settings", "Plugin", content)
            .is_none());
    }

    #[test]
    fn hides_the_info_button_without_an_entity_read() {
        fn content(_: &'static str) -> (&'static str, &'static str) {
            ("Plugin", "About.")
        }
        CONFIRM.get_or_init(|| ConfirmModal {
            api: AppApi(0),
            slot: 0,
            builder: 0,
            layout: Confirm::Records { cancel_drop: 0 },
        });
        modals_without_an_entity_read();
        assert!(Gpui.info_button(|| Div::EMPTY, "info", "Plugin", content).is_none());
    }

    #[test]
    fn hides_the_profile_button_without_the_profile_opener() {
        TOOLTIP.get_or_init(|| Tooltip {
            text: 0x260,
            position: 0x329,
        });
        assert!(PROFILE.get().is_none());
        assert!(Gpui
            .profile_button(|| Div::EMPTY, "author", "prism", UserId::new(390884143749136386))
            .is_none());
    }

    fn modals_without_an_entity_read() {
        let modals = MODALS.get_or_init(|| Modals {
            settings: 0,
            entity: Err("no entity read".to_owned()),
            update: 0,
        });
        assert_eq!(modals.entity, Err("no entity read".to_owned()));
    }

    const WINDOWS: [Register; 4] = [Register::RCX, Register::RDX, Register::R8, Register::R9];
    const SYSV: [Register; 4] = [Register::RDI, Register::RSI, Register::RDX, Register::RCX];
    const OTHER: &str = "an instruction other than a push, a stack reservation or spill, a register move, an id load or a lea from the app or the stack sits before the call";

    fn entities(bytes: &[u8], args: [Register; 4]) -> Result<(u64, usize), &'static str> {
        let read = Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE);
        app_entities(read, args).map(|(call, entities)| (call.ip(), entities))
    }

    fn profile_wrapper(wrapper: &[u8], args: [Register; 4]) -> Result<usize, String> {
        let mut memory = vec![0xcc; 0x200];
        memory[..wrapper.len()].copy_from_slice(wrapper);
        let image = Image::new(memory.as_ptr() as usize, memory.len());
        profile_slot(&image, image.base + 0x180, image.base, args).map(|(_, slot)| slot)
    }

    #[test]
    fn a_windows_wrapper_loads_a_register_with_push_and_pop() {
        // ASM: call api, mov [rsp+0x20] rcx, mov [rsp+0x28] rdx, mov [rsp+0x30] r8, mov [rsp+0x38] r9, mov [rsp+0x40] rsi, push 3, pop r9, mov rax [rax+0x58], call rax.
        let wrapper = [
            0xe8, 0x7b, 0x01, 0, 0, 0x48, 0x89, 0x4c, 0x24, 0x20, 0x48, 0x89, 0x54, 0x24, 0x28, 0x4c, 0x89, 0x44, 0x24,
            0x30, 0x4c, 0x89, 0x4c, 0x24, 0x38, 0x48, 0x89, 0x74, 0x24, 0x40, 0x6a, 0x03, 0x41, 0x59, 0x48, 0x8b, 0x40,
            0x58, 0xff, 0xd0,
        ];
        assert_eq!(profile_wrapper(&wrapper, WINDOWS), Ok(0x58));
    }

    #[test]
    fn a_windows_wrapper_passes_nothing_by_push() {
        // ASM: call api, mov [rsp+0x20] rcx, mov [rsp+0x28] rdx, mov [rsp+0x30] r8, mov [rsp+0x38] r9, mov [rsp+0x40] rsi, push rbx, mov rax [rax+0x58], call rax.
        let wrapper = [
            0xe8, 0x7b, 0x01, 0, 0, 0x48, 0x89, 0x4c, 0x24, 0x20, 0x48, 0x89, 0x54, 0x24, 0x28, 0x4c, 0x89, 0x44, 0x24,
            0x30, 0x4c, 0x89, 0x4c, 0x24, 0x38, 0x48, 0x89, 0x74, 0x24, 0x40, 0x53, 0x48, 0x8b, 0x40, 0x58, 0xff, 0xd0,
        ];
        assert_eq!(profile_wrapper(&wrapper, WINDOWS), Ok(0x58));
    }

    #[test]
    fn a_sysv_wrapper_passes_the_last_arguments_by_push() {
        // ASM: call api, push rbx, push r12, push 5, mov rax [rax+0x58], call rax.
        let wrapper = [
            0xe8, 0x7b, 0x01, 0, 0, 0x53, 0x41, 0x54, 0x6a, 0x05, 0x48, 0x8b, 0x40, 0x58, 0xff, 0xd0,
        ];
        assert_eq!(profile_wrapper(&wrapper, SYSV), Ok(0x58));
    }

    #[test]
    fn a_sysv_push_popped_into_a_register_is_not_an_argument() {
        // ASM: call api, push rbx, push r12, push 5, push 1, pop rdx, mov rax [rax+0x58], call rax.
        let wrapper = [
            0xe8, 0x7b, 0x01, 0, 0, 0x53, 0x41, 0x54, 0x6a, 0x05, 0x6a, 0x01, 0x5a, 0x48, 0x8b, 0x40, 0x58, 0xff, 0xd0,
        ];
        assert_eq!(profile_wrapper(&wrapper, SYSV), Ok(0x58));
    }

    #[test]
    fn reads_the_entity_map_offset_from_the_real_entity_read() {
        // ASM: push rsi, push rdi, sub rsp 0x48, lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x56, 0x57, 0x48, 0x83, 0xec, 0x48, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89,
            0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Ok((0x1013, 0x28)));
    }

    #[test]
    fn reads_another_entity_map_offset() {
        // ASM: push rsi, push rdi, sub rsp 0x48, lea rax [rdx+0x30], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x56, 0x57, 0x48, 0x83, 0xec, 0x48, 0x48, 0x8d, 0x42, 0x30, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89,
            0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Ok((0x1013, 0x30)));
    }

    #[test]
    fn reads_the_ids_before_the_lea() {
        // ASM: mov eax [rcx], mov r8d [rcx+4], lea rcx [rdx+0x28], mov edx eax, call.
        let read = [
            0x8b, 0x01, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x8d, 0x4a, 0x28, 0x89, 0xc2, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Ok((0x100c, 0x28)));
    }

    #[test]
    fn reads_the_sysv_entity_read() {
        // ASM: mov eax [rdi], mov edx [rdi+4], lea rdi [rsi+0x28], mov esi eax, call.
        let read = [
            0x8b, 0x07, 0x8b, 0x57, 0x04, 0x48, 0x8d, 0x7e, 0x28, 0x89, 0xc6, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, SYSV), Ok((0x100b, 0x28)));
    }

    #[test]
    fn reads_the_sysv_entity_read_through_a_got_slot() {
        // ASM: mov eax [rdi], mov edx [rdi+4], lea rdi [rsi+0x28], mov esi eax, call [rip+0].
        let read = [
            0x8b, 0x07, 0x8b, 0x57, 0x04, 0x48, 0x8d, 0x7e, 0x28, 0x89, 0xc6, 0xff, 0x15, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, SYSV), Ok((0x100b, 0x28)));
    }

    #[test]
    fn names_a_sysv_lookup_through_a_slot_holding_zero() {
        // ASM: mov eax [rdi], mov edx [rdi+4], lea rdi [rsi+0x28], mov esi eax, call [rip+0x1f].
        let mut memory = [0u8; 0x40];
        memory[..0x11].copy_from_slice(&[
            0x8b, 0x07, 0x8b, 0x57, 0x04, 0x48, 0x8d, 0x7e, 0x28, 0x89, 0xc6, 0xff, 0x15, 0x1f, 0, 0, 0,
        ]);
        let image = Image::new(memory.as_ptr() as usize, memory.len());
        let read = Decoder::with_ip(64, &memory, image.base as u64, DecoderOptions::NONE);
        let (call, _) = app_entities(read, SYSV).unwrap();
        assert_eq!(
            lookup_function(&image, image.base, &call),
            Err(format!(
                "entity read {:#x}: the lookup call at {:#x} goes through an unresolved slot",
                image.base,
                image.base + 0xb
            ))
        );
    }

    #[test]
    fn reads_the_ids_through_temporaries() {
        // ASM: lea r8 [rdx+0x28], mov edx [rcx], mov eax [rcx+4], mov rcx r8, mov r8d eax, call.
        let read = [
            0x4c, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x8b, 0x41, 0x04, 0x4c, 0x89, 0xc1, 0x41, 0x89, 0xc0, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Ok((0x100f, 0x28)));
    }

    #[test]
    fn refuses_a_call_without_the_ids() {
        // ASM: lea rcx [rdx+0x28], call.
        let read = [0x48, 0x8d, 0x4a, 0x28, 0xe8, 0, 0, 0, 0];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the second argument is not the entity's low id word")
        );
    }

    #[test]
    fn refuses_swapped_id_words() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx+4], mov r8d [rcx], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x51, 0x04, 0x44, 0x8b, 0x01, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the second argument is not the entity's low id word")
        );
    }

    #[test]
    fn refuses_an_id_read_from_the_map() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov rcx rax, mov r8d [rcx+4], call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x48, 0x89, 0xc1, 0x44, 0x8b, 0x41, 0x04, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a load before the call reads from somewhere other than the entity")
        );
    }

    #[test]
    fn refuses_an_entity_field_past_the_id() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+8], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x08, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a load before the call reads an entity field other than the id words")
        );
    }

    #[test]
    fn refuses_a_64_bit_id_load() {
        // ASM: lea rax [rdx+0x28], mov rdx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x48, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a load before the call is not a 32-bit read")
        );
    }

    #[test]
    fn refuses_a_high_id_overwritten_by_the_map() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, mov r8 rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0x49, 0x89, 0xc0, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the third argument is not the entity's high id word")
        );
    }

    #[test]
    fn refuses_a_map_left_outside_the_first_argument() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the first argument is not the app plus an offset")
        );
    }

    #[test]
    fn refuses_a_map_truncated_to_32_bits() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov ecx eax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the first argument is not the app plus an offset")
        );
    }

    #[test]
    fn refuses_a_lea_from_the_entity() {
        // ASM: lea rax [rcx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x41, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a lea before the call reads from somewhere other than the app or the stack")
        );
    }

    #[test]
    fn refuses_a_far_entity_map() {
        // ASM: lea rax [rdx+0x1000], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x82, 0x00, 0x10, 0x00, 0x00, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the entity map offset is not below the map limit")
        );
    }

    #[test]
    fn refuses_a_call_through_a_slot() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call [rip].
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xff, 0x15, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the first call is not a direct near call")
        );
    }

    #[test]
    fn refuses_a_read_without_a_call() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1,
        ];
        assert_eq!(entities(&read, WINDOWS), Err("no call before the function ends"));
    }

    #[test]
    fn refuses_a_16_bit_move() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, mov cx ax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0x66, 0x89, 0xc1, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a register move before the call is narrower than 32 bits")
        );
    }

    #[test]
    fn refuses_a_window_past_the_function_end() {
        // ASM: ret, int3, int3, lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0xc3, 0xcc, 0xcc, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_cwd_before_the_call() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, cwd, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0x66, 0x99, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_rdtsc_before_the_call() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, rdtsc, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0x0f, 0x31, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_rep_movsb_before_the_call() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, rep movsb, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xf3, 0xa4, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_xadd_before_the_call() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, xadd eax edx, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0x0f, 0xc1, 0xd0, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_mul_before_the_call() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, mul rsi, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0x48, 0xf7, 0xe6, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_an_immediate_low_id() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, mov edx 1, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xba, 0x01, 0, 0, 0, 0xe8, 0,
            0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_a_move_into_the_stack_pointer() {
        // ASM: mov rsp rdx, sub rsp 8, mov rax rsp, mov edx [rcx], mov r8d [rcx+4], lea rcx [rax+0x30], call.
        let read = [
            0x48, 0x89, 0xd4, 0x48, 0x83, 0xec, 0x08, 0x48, 0x89, 0xe0, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x8d,
            0x48, 0x30, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("the stack pointer is written other than by a push or a stack reservation")
        );
    }

    #[test]
    fn refuses_a_write_to_the_fourth_windows_argument() {
        // ASM: lea rax [rdx+0x28], mov r9 rdx, mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x49, 0x89, 0xd1, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("an argument register past the third is written before the call")
        );
    }

    #[test]
    fn refuses_a_write_to_the_fourth_sysv_argument() {
        // ASM: lea rax [rsi+0x28], mov rcx rsi, mov esi [rdi], mov edx [rdi+4], mov rdi rax, call.
        let read = [
            0x48, 0x8d, 0x46, 0x28, 0x48, 0x89, 0xf1, 0x8b, 0x37, 0x8b, 0x57, 0x04, 0x48, 0x89, 0xc7, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, SYSV),
            Err("an argument register past the third is written before the call")
        );
    }

    #[test]
    fn reads_past_a_frame_setup_and_a_spill() {
        // ASM: endbr64, push rbp, sub rsp 0x30, lea rbp [rsp+0x30], mov [rsp+8] rbx, lea rax [rdx+0x28],
        // ASM: mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0xf3, 0x0f, 0x1e, 0xfa, 0x55, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x6c, 0x24, 0x30, 0x48, 0x89, 0x5c, 0x24,
            0x08, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Ok((0x1020, 0x28)));
    }

    #[test]
    fn refuses_a_spill_off_the_stack() {
        // ASM: mov [rcx+8] rbx, lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x89, 0x59, 0x08, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8,
            0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_a_spill_through_an_index() {
        // ASM: mov [rsp+rbx+8] rbx, lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x89, 0x5c, 0x1c, 0x08, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1,
            0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_a_spill_through_a_segment() {
        // ASM: mov gs:[rsp+8] rbx, lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x65, 0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89,
            0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_a_32_bit_spill() {
        // ASM: mov [rsp+8] ebx, lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x89, 0x5c, 0x24, 0x08, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8,
            0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_a_sub_from_the_map() {
        // ASM: lea rax [rdx+0x28], sub rax 8, mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x48, 0x83, 0xe8, 0x08, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8,
            0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_an_8_bit_id_load() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov dl [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x8a, 0x51, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0,
            0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a load before the call is not a 32-bit read")
        );
    }

    #[test]
    fn refuses_an_id_load_through_an_index() {
        // ASM: lea rax [rdx+0x28], mov edx [rcx+rbx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x8b, 0x14, 0x19, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a load before the call reads from somewhere other than the entity")
        );
    }

    #[test]
    fn refuses_an_id_load_through_a_segment() {
        // ASM: lea rax [rdx+0x28], mov edx gs:[rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x65, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a load before the call reads from somewhere other than the entity")
        );
    }

    #[test]
    fn refuses_an_id_load_through_a_32_bit_base() {
        // ASM: lea rax [rdx+0x28], mov edx [ecx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x42, 0x28, 0x67, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a load before the call reads from somewhere other than the entity")
        );
    }

    #[test]
    fn refuses_a_32_bit_lea() {
        // ASM: lea eax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(entities(&read, WINDOWS), Err(OTHER));
    }

    #[test]
    fn refuses_a_lea_through_an_index() {
        // ASM: lea rax [rdx+rbx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x48, 0x8d, 0x44, 0x1a, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a lea before the call reads from somewhere other than the app or the stack")
        );
    }

    #[test]
    fn refuses_a_lea_through_a_32_bit_base() {
        // ASM: lea rax [edx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call.
        let read = [
            0x67, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(
            entities(&read, WINDOWS),
            Err("a lea before the call reads from somewhere other than the app or the stack")
        );
    }

    #[test]
    fn reads_a_lookup_call_past_0x20_bytes_into_the_function() {
        let mut memory = vec![0u8; 0x3000];
        let mut put = |at: usize, bytes: &[u8]| memory[at..at + bytes.len()].copy_from_slice(bytes);
        put(0x3c, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x9c, &0x1000u32.to_le_bytes());
        put(0xac, &0x1000u32.to_le_bytes());
        put(0x120, &0x2000u32.to_le_bytes());
        put(0x124, &12u32.to_le_bytes());
        put(0x2000, &[0x1000u32, 0x1040, 0x2100].map(u32::to_le_bytes).concat());
        // ASM: push rbx, push rbp, push rsi, push rdi, push r12, push r13, push r14, push r15, sub rsp 0x1000,
        // ASM: lea rax [rdx+0x28], mov edx [rcx], mov r8d [rcx+4], mov rcx rax, call +0.
        put(
            0x1000,
            &[
                0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x81, 0xec, 0x00, 0x10,
                0x00, 0x00, 0x48, 0x8d, 0x42, 0x28, 0x8b, 0x11, 0x44, 0x8b, 0x41, 0x04, 0x48, 0x89, 0xc1, 0xe8, 0, 0,
                0, 0,
            ],
        );
        let image = Image::loaded(memory.as_ptr() as usize, memory.len());
        assert_eq!(
            entity_lookup(&image, image.base + 0x1000, WINDOWS),
            Ok(EntityLookup {
                function: image.base + 0x1025,
                entities: 0x28
            })
        );
    }

    const AGREED: ConfirmCall = ConfirmCall {
        builder: 0x1000,
        api: 0x2000,
        confirm: 0x670,
        body: 0xf0,
        body_drop: Ok(0x3000),
    };

    struct Located {
        layout: Result<Confirm, String>,
        called: std::cell::RefCell<Vec<String>>,
    }

    impl Located {
        fn new(layout: Result<Confirm, String>) -> Located {
            Located {
                layout,
                called: std::cell::RefCell::new(Vec::new()),
            }
        }

        fn call(&self, what: String) {
            self.called.borrow_mut().push(what);
        }
    }

    impl FeatureLocators for Located {
        fn confirm_layout(&self, call: &ConfirmCall) -> Result<Confirm, String> {
            self.call(format!("confirm_layout {:#x}", call.builder));
            self.layout.clone()
        }

        fn scope(&self) -> Result<usize, String> {
            self.call("scope".to_owned());
            Ok(0x10)
        }

        fn avatars(&self) -> Result<Avatars, String> {
            self.call("avatars".to_owned());
            Ok(Avatars {
                session: 0x11,
                url: 0x12,
                image: 0x13,
                image_flag: 0x14,
                new: 0x15,
                source: 0x16,
                into_any: 0x17,
                size: 0x18,
            })
        }

        fn tooltip(&self) -> Result<Tooltip, String> {
            self.call("tooltip".to_owned());
            Ok(Tooltip {
                text: 0x260,
                position: 0x329,
            })
        }

        fn inputs(&self, lookup: EntityLookup) -> Result<Inputs, String> {
            self.call(format!("inputs {:#x}", lookup.function));
            Ok(Inputs {
                lookup,
                field_new: 0x21,
                field_value: 0x22,
                value_at: 0x98,
                field_size: 0xe8,
                input_new: 0x23,
                input_child: 0x24,
            })
        }

        fn placeholder(&self, inputs: &Inputs) -> Result<usize, String> {
            self.call(format!("placeholder {:#x}", inputs.field_new));
            Ok(0x25)
        }

        fn callers(&self, api: AppApi) -> Vec<usize> {
            self.call(format!("callers {:#x}", api.0));
            vec![0x31, 0x32]
        }

        fn profile(&self, api: AppApi, api_callers: &[usize]) -> Result<Profile, String> {
            self.call(format!("profile {:#x} {api_callers:x?}", api.0));
            Ok(Profile {
                api,
                slot: 0x7f8,
                context: 0x41,
                flag: 0x51,
                wrapper: 0x42,
                image: (0, 0),
            })
        }

        fn views(&self, api: AppApi, api_callers: &[usize]) -> Result<Views, String> {
            self.call(format!("views {:#x} {api_callers:x?}", api.0));
            Ok(Views {
                api,
                open: 0x660,
                close: 0x6b0,
                upgrade: 0x51,
                modal_new: 0x52,
                modal_child: 0x53,
                modal_any: 0x54,
                on_close: 0x240,
            })
        }
    }

    const ENTITY: EntityRead = EntityRead {
        read: 0x60,
        workspace: 0x290,
        lookup: EntityLookup {
            function: 0x61,
            entities: 0x28,
        },
    };

    fn called(located: &Located) -> Vec<String> {
        located.called.borrow().clone()
    }

    #[test]
    fn a_failed_confirm_walk_turns_off_only_the_features_that_need_the_app_api() {
        let located = Located::new(Ok(Confirm::Records { cancel_drop: 0x70 }));
        let walk = "confirm modal API not found (no confirm dialog has a site), refused: SWITCH_SUBSYSTEM_BODY (no lea of its intl record)";
        let found = features(&located, &Ok(ENTITY), Err(walk.to_owned()));
        assert_eq!(found.confirm.err().as_deref(), Some(walk));
        assert_eq!(
            found.profile.err().as_deref(),
            Some("the app API getter is missing, only the confirm walk finds it")
        );
        assert_eq!(
            found.views.err().as_deref(),
            Some("the app API getter is missing, only the confirm walk finds it")
        );
        assert_eq!(found.scope, Ok(0x10));
        assert_eq!(found.avatars.map(|avatars| avatars.size), Ok(0x18));
        assert_eq!(found.tooltip.map(|tooltip| tooltip.position), Ok(0x329));
        let (inputs, placeholder) = found.inputs.unwrap();
        assert_eq!((inputs.lookup, placeholder), (ENTITY.lookup, Ok(0x25)));
        assert_eq!(
            called(&located),
            ["scope", "avatars", "tooltip", "inputs 0x61", "placeholder 0x21"]
        );
    }

    #[test]
    fn a_confirm_body_that_does_not_fit_keeps_profiles_and_views_on_the_agreed_getter() {
        let refusal = "confirm builder does not set a cancel and the variant";
        let located = Located::new(Err(refusal.to_owned()));
        let found = features(&located, &Ok(ENTITY), Ok(AGREED));
        assert_eq!(found.confirm.err().as_deref(), Some(refusal));
        assert_eq!(found.profile.map(|profile| profile.api), Ok(AppApi(0x2000)));
        assert_eq!(found.views.map(|views| views.api), Ok(AppApi(0x2000)));
        assert_eq!(
            called(&located),
            [
                "callers 0x2000",
                "confirm_layout 0x1000",
                "scope",
                "avatars",
                "tooltip",
                "inputs 0x61",
                "placeholder 0x21",
                "profile 0x2000 [31, 32]",
                "views 0x2000 [31, 32]",
            ]
        );
    }

    #[test]
    fn refuses_an_intl_record_body_whose_dialogs_reach_different_body_drops() {
        let memory = vec![0u8; 0x100];
        let image = Image::loaded(memory.as_ptr() as usize, memory.len());
        let call = ConfirmCall {
            body_drop: Err(BodyDropRefusal::Disagree {
                one: "SWITCH_SUBSYSTEM_BODY",
                other: "RESET_VOICE_SETTINGS_BODY",
            }),
            ..AGREED
        };
        assert_eq!(
            confirm_body(&image, &call),
            Err(
                "confirm dialogs SWITCH_SUBSYSTEM_BODY and RESET_VOICE_SETTINGS_BODY reach different body drops"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_resolved_confirm_walk_builds_the_confirm_modal_from_the_agreed_call() {
        let located = Located::new(Ok(Confirm::Records { cancel_drop: 0x70 }));
        let confirm = features(&located, &Ok(ENTITY), Ok(AGREED)).confirm.unwrap();
        assert_eq!(
            (confirm.api, confirm.slot, confirm.builder, confirm.layout),
            (AppApi(0x2000), 0x670, 0x1000, Confirm::Records { cancel_drop: 0x70 })
        );
    }

    #[test]
    fn a_missing_entity_lookup_turns_off_only_the_text_inputs() {
        let located = Located::new(Ok(Confirm::Records { cancel_drop: 0x70 }));
        let entity = Err("entity read 0x60: no call before the function ends".to_owned());
        let found = features(&located, &entity, Ok(AGREED));
        assert_eq!(found.inputs.err().as_deref(), Some("the entity lookup is missing"));
        assert!(found.confirm.is_ok());
        assert_eq!(found.scope, Ok(0x10));
        assert!(found.avatars.is_ok() && found.tooltip.is_ok());
        assert!(found.profile.is_ok() && found.views.is_ok());
        assert!(!called(&located)
            .iter()
            .any(|what| what.starts_with("inputs") || what.starts_with("placeholder")));
    }

    fn walked(opener: usize) -> Walked {
        Walked {
            call: AGREED,
            opener,
            wrapper: opener + 1,
        }
    }

    #[test]
    fn refuses_two_confirm_dialogs_that_walk_through_one_opener() {
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
                Ok(Walked {
                    wrapper: 0x201,
                    ..walked(0x100)
                }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err("confirm dialogs SWITCH_SUBSYSTEM_BODY and USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY walk through one opener 0x100, so they count as one walk".to_owned())
        );
    }

    #[test]
    fn refuses_two_confirm_dialogs_that_walk_through_one_wrapper() {
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
                Ok(Walked {
                    opener: 0x200,
                    ..walked(0x100)
                }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err("confirm dialogs SWITCH_SUBSYSTEM_BODY and USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY walk through one wrapper 0x101, so they count as one walk".to_owned())
        );
    }

    #[test]
    fn names_the_confirm_dialogs_that_agree() {
        let found = [
            ("RESET_VOICE_SETTINGS_BODY", Err(WalkRefusal::NoOpener { site: 0x10 })),
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
                Ok(walked(0x200)),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Ok(Agreed {
                call: AGREED,
                dialogs: vec![
                    "SWITCH_SUBSYSTEM_BODY",
                    "USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY"
                ],
                refused: vec![("RESET_VOICE_SETTINGS_BODY", WalkRefusal::NoOpener { site: 0x10 })],
            })
        );
    }

    #[test]
    fn the_agreed_line_names_the_furthest_step_of_each_dialog_that_did_not_resolve() {
        let found = [
            ("RESET_VOICE_SETTINGS_BODY", Err(WalkRefusal::NoOpener { site: 0x10 })),
            (
                "RESET_VOICE_SETTINGS_BODY",
                Err(WalkRefusal::NoSlot {
                    wrapper: 0x20,
                    getter: 0x30,
                }),
            ),
            ("SWITCH_SUBSYSTEM_BODY", Err(WalkRefusal::NoWrapper { opener: 0x40 })),
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
                Ok(walked(0x200)),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found).map(|agreed| agreed.line()),
            Ok("confirm modal API agreed by 2 of 4 confirm dialogs (SWITCH_SUBSYSTEM_BODY, USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY), refused: RESET_VOICE_SETTINGS_BODY (wrapper 0x20 reads no slot from what getter 0x30 returns)".to_owned())
        );
    }

    #[test]
    fn keeps_the_confirm_api_without_a_body_drop_when_wrappers_reach_different_ones() {
        let other = ConfirmCall {
            body_drop: Ok(0x4000),
            ..AGREED
        };
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "RESET_VOICE_SETTINGS_BODY",
                Ok(Walked {
                    call: other,
                    ..walked(0x300)
                }),
            ),
        ];
        let agreed = agree_on_confirm(found).unwrap();
        assert_eq!(
            agreed.call,
            ConfirmCall {
                builder: 0x1000,
                api: 0x2000,
                confirm: 0x670,
                body: 0xf0,
                body_drop: Err(BodyDropRefusal::Disagree {
                    one: "SWITCH_SUBSYSTEM_BODY",
                    other: "RESET_VOICE_SETTINGS_BODY"
                }),
            }
        );
        assert_eq!(agreed.dialogs, ["SWITCH_SUBSYSTEM_BODY", "RESET_VOICE_SETTINGS_BODY"]);
    }

    #[test]
    fn every_confirm_title_names_a_confirm_dialog() {
        let named: Vec<(Option<&str>, &[u8])> = CONFIRM_TITLES
            .iter()
            .map(|&(dialog, title)| (CONFIRM_BODIES.get(dialog).copied(), title))
            .collect();
        assert_eq!(
            named,
            [(
                Some("RESET_VOICE_SETTINGS_BODY"),
                &b"RESET_VOICE_AND_VIDEO_SETTINGS"[..]
            )]
        );
    }

    #[test]
    fn keeps_the_confirm_api_without_a_body_drop_when_one_wrapper_has_none() {
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "RESET_VOICE_SETTINGS_BODY",
                Ok(Walked {
                    call: ConfirmCall {
                        body_drop: Err(BodyDropRefusal::NoTailJump),
                        ..AGREED
                    },
                    ..walked(0x300)
                }),
            ),
        ];
        let agreed = agree_on_confirm(found).unwrap();
        assert_eq!(agreed.call.body_drop, Err(BodyDropRefusal::NoTailJump));
        assert_eq!(agreed.call.api_fields(), (0x1000, 0x2000, 0x670, 0xf0));
    }

    #[test]
    fn names_two_different_dialogs_when_body_drops_differ() {
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "SWITCH_SUBSYSTEM_BODY",
                Ok(Walked {
                    call: ConfirmCall {
                        body_drop: Ok(0x4000),
                        ..AGREED
                    },
                    ..walked(0x200)
                }),
            ),
            ("RESET_VOICE_SETTINGS_BODY", Ok(walked(0x300))),
        ];
        assert_eq!(
            agree_on_confirm(found).map(|agreed| agreed.call.body_drop),
            Ok(Err(BodyDropRefusal::Disagree {
                one: "SWITCH_SUBSYSTEM_BODY",
                other: "RESET_VOICE_SETTINGS_BODY"
            }))
        );
    }

    #[test]
    fn refuses_confirm_dialogs_that_reach_different_builders() {
        let other = ConfirmCall {
            builder: 0x1100,
            ..AGREED
        };
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "RESET_VOICE_SETTINGS_BODY",
                Ok(Walked {
                    call: other,
                    ..walked(0x300)
                }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err(
                "confirm dialogs SWITCH_SUBSYSTEM_BODY and RESET_VOICE_SETTINGS_BODY disagree on the confirm modal API"
                    .to_owned()
            )
        );
    }

    #[test]
    fn refuses_confirm_dialogs_that_reach_different_getters() {
        let other = ConfirmCall { api: 0x2100, ..AGREED };
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "RESET_VOICE_SETTINGS_BODY",
                Ok(Walked {
                    call: other,
                    ..walked(0x300)
                }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err(
                "confirm dialogs SWITCH_SUBSYSTEM_BODY and RESET_VOICE_SETTINGS_BODY disagree on the confirm modal API"
                    .to_owned()
            )
        );
    }

    #[test]
    fn refuses_confirm_dialogs_that_reach_different_body_sizes() {
        let other = ConfirmCall { body: 0x28, ..AGREED };
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "RESET_VOICE_SETTINGS_BODY",
                Ok(Walked {
                    call: other,
                    ..walked(0x300)
                }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err(
                "confirm dialogs SWITCH_SUBSYSTEM_BODY and RESET_VOICE_SETTINGS_BODY disagree on the confirm modal API"
                    .to_owned()
            )
        );
    }

    #[test]
    fn refuses_confirm_dialogs_that_reach_different_slots() {
        let other = ConfirmCall {
            confirm: 0x678,
            ..AGREED
        };
        let found = [
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "RESET_VOICE_SETTINGS_BODY",
                Ok(Walked {
                    call: other,
                    ..walked(0x300)
                }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err(
                "confirm dialogs SWITCH_SUBSYSTEM_BODY and RESET_VOICE_SETTINGS_BODY disagree on the confirm modal API"
                    .to_owned()
            )
        );
    }

    #[test]
    fn names_every_refusal_when_no_confirm_dialog_resolves() {
        let found = [
            ("RESET_VOICE_SETTINGS_BODY", Err(WalkRefusal::NoOpener { site: 0x10 })),
            (
                "SWITCH_SUBSYSTEM_BODY",
                Err(WalkRefusal::NoSlot {
                    wrapper: 0x20,
                    getter: 0x30,
                }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err("confirm modal API not found (2 sites), refused: RESET_VOICE_SETTINGS_BODY (no call after the record at 0x10), SWITCH_SUBSYSTEM_BODY (wrapper 0x20 reads no slot from what getter 0x30 returns)".to_owned())
        );
    }

    #[test]
    fn refuses_the_confirm_api_when_only_one_dialog_resolves() {
        let found = [
            ("RESET_VOICE_SETTINGS_BODY", Err(WalkRefusal::NoSite)),
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            ("SWITCH_SUBSYSTEM_BODY", Ok(walked(0x100))),
            (
                "USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
                Err(WalkRefusal::NoBodySize { wrapper: 0x40 }),
            ),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err("only one of 4 confirm dialogs resolved (SWITCH_SUBSYSTEM_BODY), refused: RESET_VOICE_SETTINGS_BODY (no lea of its intl record), USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY (wrapper 0x40 copies no body of a known size)".to_owned())
        );
    }

    #[test]
    fn names_a_confirm_dialog_whose_record_nothing_loads() {
        assert_eq!(
            agree_on_confirm([("RESET_VOICE_SETTINGS_BODY", Err(WalkRefusal::NoSite))]),
            Err(
                "confirm modal API not found (no confirm dialog has a site), refused: RESET_VOICE_SETTINGS_BODY (no lea of its intl record)"
                    .to_owned()
            )
        );
    }

    #[test]
    fn counts_only_the_sites_found_when_no_confirm_dialog_resolves() {
        let found = [
            ("RESET_VOICE_SETTINGS_BODY", Err(WalkRefusal::NoSite)),
            ("SWITCH_SUBSYSTEM_BODY", Err(WalkRefusal::NoOpener { site: 0x10 })),
        ];
        assert_eq!(
            agree_on_confirm(found),
            Err("confirm modal API not found (1 site), refused: RESET_VOICE_SETTINGS_BODY (no lea of its intl record), SWITCH_SUBSYSTEM_BODY (no call after the record at 0x10)".to_owned())
        );
    }

    #[test]
    fn reports_the_step_furthest_into_the_confirm_walk() {
        let steps = [
            WalkRefusal::NoSite,
            WalkRefusal::NoOpener { site: 0x50 },
            WalkRefusal::UnreadableOpener { at: 0x50 },
            WalkRefusal::NoWrapper { opener: 0x50 },
            WalkRefusal::UnreadableWrapper { wrapper: 0x10 },
            WalkRefusal::NoGetter { wrapper: 0x50 },
            WalkRefusal::IndirectGetter {
                wrapper: 0x50,
                call: 0x50,
            },
            WalkRefusal::NoSlot {
                wrapper: 0x50,
                getter: 0x50,
            },
            WalkRefusal::NoBodySize { wrapper: 0x10 },
        ];
        for pair in steps.windows(2) {
            assert!(pair[0] < pair[1], "{:?} is not before {:?}", pair[0], pair[1]);
        }
        assert_eq!(
            WalkRefusal::NoBodySize { wrapper: 0x10 }.describe(),
            "wrapper 0x10 copies no body of a known size"
        );
    }

    #[test]
    fn accepts_an_entity_id_loaded_in_two_halves() {
        // ASM: mov eax [rcx+8], mov edx [rcx+0xc], mov r8 [rcx], mov ecx eax, jmp.
        let lookup = decoded(
            0x1000,
            &[
                0x8b, 0x41, 0x08, 0x8b, 0x51, 0x0c, 0x4c, 0x8b, 0x01, 0x89, 0xc1, 0xe9, 0, 0, 0, 0,
            ],
        );
        assert!(reads_app_and_entity_id(&lookup, Register::RCX));
    }

    #[test]
    fn accepts_an_entity_id_loaded_whole() {
        // ASM: mov rax [rcx+8], mov r8 [rcx], jmp.
        let lookup = decoded(0x1000, &[0x48, 0x8b, 0x41, 0x08, 0x4c, 0x8b, 0x01, 0xe9, 0, 0, 0, 0]);
        assert!(reads_app_and_entity_id(&lookup, Register::RCX));
    }

    #[test]
    fn refuses_id_halves_that_are_stored() {
        // ASM: mov [rcx+8] eax, mov [rcx+0xc] edx, mov r8 [rcx], jmp.
        let lookup = decoded(
            0x1000,
            &[0x89, 0x41, 0x08, 0x89, 0x51, 0x0c, 0x4c, 0x8b, 0x01, 0xe9, 0, 0, 0, 0],
        );
        assert!(!reads_app_and_entity_id(&lookup, Register::RCX));
    }

    #[test]
    fn refuses_an_entity_id_with_only_its_low_half() {
        // ASM: mov eax [rcx+8], mov r8 [rcx], jmp.
        let lookup = decoded(0x1000, &[0x8b, 0x41, 0x08, 0x4c, 0x8b, 0x01, 0xe9, 0, 0, 0, 0]);
        assert!(!reads_app_and_entity_id(&lookup, Register::RCX));
    }

    #[test]
    fn refuses_id_halves_read_past_a_tail_jump() {
        // ASM: mov r8 [rcx], jmp, mov eax [rcx+8], mov edx [rcx+0xc].
        let lookup = decoded(
            0x1000,
            &[0x4c, 0x8b, 0x01, 0xe9, 0, 0, 0, 0, 0x8b, 0x41, 0x08, 0x8b, 0x51, 0x0c],
        );
        assert!(!reads_app_and_entity_id(&lookup, Register::RCX));
    }

    #[test]
    fn accepts_a_call_through_the_loaded_slot() {
        let call = decoded(0x1000, &[0xFF, 0xD1]);
        assert!(calls_through(
            &decoded(0x1000, &[0x48, 0x89, 0xC1]),
            Register::RAX,
            &call[0],
            Abi::Win64
        ));
        let guard = decoded(0x1000, &[0xFF, 0x15, 0, 0, 0, 0]);
        assert!(calls_through(&[], Register::RAX, &guard[0], Abi::Win64));
    }

    #[test]
    fn refuses_a_direct_call_after_the_slot_load() {
        let call = decoded(0x1000, &[0xE8, 0, 0, 0, 0]);
        assert!(!calls_through(&[], Register::RAX, &call[0], Abi::Win64));
    }

    #[test]
    fn refuses_a_got_call_as_the_slot_call_on_sysv() {
        let got = decoded(0x1000, &[0xFF, 0x15, 0, 0, 0, 0]);
        assert!(!calls_through(&[], Register::RAX, &got[0], Abi::SysV));
    }

    #[test]
    fn refuses_a_slot_register_lost_before_the_call() {
        let call = decoded(0x1000, &[0xFF, 0xD0]);
        assert!(!calls_through(
            &decoded(0x1000, &[0xE8, 0, 0, 0, 0]),
            Register::RAX,
            &call[0],
            Abi::SysV
        ));
        let overwritten = decoded(0x1000, &[0xFF, 0xD1]);
        assert!(!calls_through(
            &decoded(0x1000, &[0x31, 0xC9]),
            Register::RCX,
            &overwritten[0],
            Abi::Win64
        ));
    }

    #[test]
    fn picks_the_child_used_most_after_modal_new() {
        assert_eq!(most_used(BTreeMap::from([(0x10, 9), (0x20, 4)])), Ok(0x10));
        assert_eq!(most_used(BTreeMap::from([(0x10, 3)])), Ok(0x10));
    }

    #[test]
    fn refuses_a_child_used_less_than_twice_as_often_as_the_next() {
        assert_eq!(
            most_used(BTreeMap::from([(0x10, 7), (0x20, 4)])),
            Err("not clear (7 uses against 4)".to_owned())
        );
    }

    #[test]
    fn refuses_a_child_tied_with_another() {
        assert_eq!(
            most_used(BTreeMap::from([(0x10, 5), (0x20, 5)])),
            Err("not clear (5 uses against 5)".to_owned())
        );
    }

    #[test]
    fn refuses_a_child_used_too_rarely() {
        assert_eq!(
            most_used(BTreeMap::from([(0x10, 2)])),
            Err("called after Modal::new only 2 times".to_owned())
        );
    }

    #[test]
    fn refuses_when_no_child_follows_modal_new() {
        assert_eq!(
            most_used(BTreeMap::new()),
            Err("not among the first methods called after Modal::new".to_owned())
        );
    }

    #[test]
    fn locates_the_windows_settings_section_parts() {
        locates_the_settings_section_parts("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_settings_section_parts() {
        locates_the_settings_section_parts("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_the_windows_confirm_modal() {
        locates_the_confirm_modal("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_confirm_modal() {
        locates_the_confirm_modal("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_the_windows_account_scope() {
        locates_the_account_scope("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_account_scope() {
        locates_the_account_scope("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_the_windows_native_avatars() {
        locates_the_native_avatars("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_native_avatars() {
        locates_the_native_avatars("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_the_windows_tooltip_fields() {
        locates_the_tooltip_fields("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_tooltip_fields() {
        locates_the_tooltip_fields("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_the_windows_text_inputs() {
        locates_the_text_inputs("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_text_inputs() {
        locates_the_text_inputs("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_the_windows_profile_opener() {
        locates_the_profile_opener("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_profile_opener() {
        locates_the_profile_opener("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_the_windows_view_modal() {
        locates_the_view_modal("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_the_linux_view_modal() {
        locates_the_view_modal("EQUICORD_TEST_ELF");
    }

    #[test]
    fn names_a_hosted_type_under_any_crate() {
        let mut memory = vec![0u8; 0x300];
        memory[0x200..0x222].copy_from_slice(b"Inputleyline::hosted::modal::Modal");
        let image = Image::new(memory.as_ptr() as usize, memory.len());
        let starts: Vec<usize> = (0x200..0x20c).map(|at| image.base + at).collect();
        assert_eq!(hosted_type(&image, "modal::Modal"), Ok(starts));
    }

    #[test]
    fn a_missing_hosted_type_has_its_own_reason() {
        let mut memory = vec![0u8; 0x300];
        memory[0x200..0x21f].copy_from_slice(b"leyline::hosted::text::TextView");
        let image = Image::new(memory.as_ptr() as usize, memory.len());
        assert_eq!(
            hosted_type(&image, "modal::Modal"),
            Err("hosted type modal::Modal not found".to_owned())
        );
    }

    #[test]
    fn names_the_referenced_hosted_types_of_the_real_image() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let mut pins = Pins::open(&image, "modal.hosted_types");
        for (name, path) in [("modal", "modal::Modal"), ("text_input", "text_input::TextInput")] {
            let found: Vec<usize> = hosted_type(&image, path)
                .unwrap()
                .into_iter()
                .map(|at| at - image.base)
                .collect();
            let refs: Vec<usize> = found
                .into_iter()
                .filter(|&at| !image.lea_refs(image.base + at).is_empty())
                .collect();
            assert!(!refs.is_empty(), "{path}");
            pins.addresses(name, refs.into_iter().map(|at| image.base + at));
        }
    }
}
