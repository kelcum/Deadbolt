use core::ffi::c_void;
use core::mem::transmute;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};

use super::locate::{abi, branch_target, call_target, decode_arm64, unwrap_arm64_call};
use super::{BASICS, Button, CONTROLS, Callback, CallbackVtable, Div, Gpui, SharedString, anchor, direct_calls};
use crate::api::SharedStringRefusal;
#[cfg(target_arch = "aarch64")]
use crate::utils::arm64;
use crate::utils::arm64::{Addressing, Ins};
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};
use crate::utils::image::{Image, Survivors, choose};

#[derive(Clone, Copy, Debug, PartialEq)]
struct EntityLookup {
    function: usize,
    entities: usize,
}

const ENTITY_MAP_MAX: usize = 0x1000;
const MAX_FIELD_TEXT_BYTES: usize = 1 << 20;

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
    api: usize,
    confirm: usize,
    builder: usize,
    wrapper: usize,
    body: usize,
}

#[derive(Debug, PartialEq)]
enum Confirm {
    Labels { cancel: usize, variant: usize },
    Records { cancel_drop: usize, payload_offset: usize },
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
        let hash = fnv1a_64(FNV1A_64_OFFSET, key.as_bytes());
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
    open: usize,
    close: usize,
    upgrade: usize,
    unlock_shared_slow: Option<usize>,
    modal_new: usize,
    modal_child: usize,
    modal_any: usize,
    modal_size: usize,
    on_close: usize,
    size_offset: Option<usize>,
}

// Mana's ModalSize enum (Sm=0 ~400px, Md=1 ~480px, Lg=2 ~680px, Xl=3 ~800px+).
// Without setting it, Modal::new leaves size = None (0xff), which defaults to Sm (400px)
// when there is no subtitle/actionbar/footer.
pub const MODAL_SIZE_SM: u8 = 0;
pub const MODAL_SIZE_MD: u8 = 1;
pub const MODAL_SIZE_LG: u8 = 2;
pub const MODAL_SIZE_XL: u8 = 3;
static CURRENT_MODAL_SIZE: AtomicU8 = AtomicU8::new(MODAL_SIZE_LG);

#[repr(C, align(16))]
struct ModalBuffer([u8; 0x400]);

pub(super) type Content = fn(&Gpui, &str) -> Div;

static MODALS: OnceLock<Modals> = OnceLock::new();
static CONFIRM: OnceLock<Confirm> = OnceLock::new();
static VIEWS: OnceLock<Views> = OnceLock::new();
// Mana Button tooltip text (Option<SharedString>) and position (Option<u8>) offsets.
pub(super) static TOOLTIP: OnceLock<(usize, usize)> = OnceLock::new();
// Phoenix's account window scope key fn: {app, entity id} -> (u64, u64) in rax:rdx.
static SCOPE: OnceLock<usize> = OnceLock::new();
// The profile card's View Full Profile: the app API slot that opens a user's full
// profile, the builder of its context argument and the context's "not from a popout"
// flag, and the wrapper Phoenix calls the slot through. See docs/re/user-profile.md.
#[derive(PartialEq)]
struct Profile {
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
    oversize_reported: bool,
    placeholder: &'static str,
}
static FIELDS: Mutex<BTreeMap<&'static str, Field>> = Mutex::new(BTreeMap::new());

/// Forget the text inputs whose id starts with `prefix`, so the next view that shows one starts it afresh.
pub fn forget_text_inputs(prefix: &str) {
    FIELDS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .retain(|id, _| !id.starts_with(prefix));
}

#[cfg(test)]
pub fn remember_text_input(id: &'static str) {
    FIELDS.lock().unwrap_or_else(|err| err.into_inner()).insert(
        id,
        Field {
            handle: [0; 0x20],
            text: String::new(),
            value: None,
            oversize_reported: false,
            placeholder: "",
        },
    );
}

#[cfg(test)]
pub fn has_text_input(id: &str) -> bool {
    FIELDS.lock().unwrap_or_else(|err| err.into_inner()).contains_key(id)
}
#[repr(C, align(16))]
struct InputBuffer([u8; 0x400]);
#[repr(C, align(16))]
struct AvatarBuffer([u8; 0x200]);
// The app and window while our modal renders, for content that reads Phoenix state.
static RENDER_APP: AtomicUsize = AtomicUsize::new(0);
pub(super) static RENDER_WINDOW: AtomicUsize = AtomicUsize::new(0);
static WORKSPACE: AtomicU64 = AtomicU64::new(0);
static GPUI_BUSY_DEPTH: AtomicUsize = AtomicUsize::new(0);
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
static REDRAW_CALLBACK: CallbackVtable = CallbackVtable::new(on_redraw_workspace as *const c_void);

pub(crate) fn workspace_id() -> u64 {
    WORKSPACE.load(Ordering::Relaxed)
}

pub(super) fn enter_gpui_busy() {
    GPUI_BUSY_DEPTH.fetch_add(1, Ordering::AcqRel);
}

pub(super) fn leave_gpui_busy() {
    GPUI_BUSY_DEPTH.fetch_sub(1, Ordering::AcqRel);
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub(super) fn is_gpui_busy() -> bool {
    GPUI_BUSY_DEPTH.load(Ordering::Acquire) != 0
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
unsafe extern "C-unwind" fn on_redraw_workspace(
    _data: *mut c_void,
    _workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    Gpui::notify_current_view(app);
}

/// Safely schedule a GPUI redraw of `UserPanels` from a top-level main-queue callback via
/// `App::update_entity` (which runs `App::flush_effects()` and wakes macOS `CVDisplayLink`).
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub(super) fn trigger_user_panels_redraw(app: *mut c_void) {
    if app.is_null() || is_gpui_busy() {
        return;
    }
    update_workspace(app, core::ptr::null_mut(), &REDRAW_CALLBACK);
}
static UPDATE_TRAMP: AtomicUsize = AtomicUsize::new(0);
// Byte copy of the settings view's api Workspace handle, refreshed on every settings render.
static WEAK: Mutex<[u8; 0x20]> = Mutex::new([0; 0x20]);
static SHOWN: Mutex<Option<(Cow<'static, str>, Content)>> = Mutex::new(None);
const WORKSPACE_TYPE: &str = "discord_desktop_app_api::workspace::Workspace";

static INFO_CALLBACK: CallbackVtable = CallbackVtable::new(on_info as *const c_void);
static CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_close as *const c_void);
static OPEN_CALLBACK: CallbackVtable = CallbackVtable::new(on_workspace as *const c_void);
static VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_view as *const c_void);
static OPEN_VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_open_view as *const c_void);
static VIEW_CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_view_close as *const c_void);
static CLOSE_VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_close_view as *const c_void);
static PROFILE_CALLBACK: CallbackVtable = CallbackVtable::new(on_profile as *const c_void);

unsafe extern "C-unwind" fn on_info(
    action: *const [usize; 3],
    _event: *const c_void,
    _window: *mut c_void,
    app: *mut c_void,
) {
    // SAFETY: our GPUI closure captures a content handler and the &'static str it is called with.
    let (title, message) = unsafe {
        let [content, id, len] = *action;
        let content: fn(&'static str) -> (&'static str, &'static str) = transmute(content);
        content(std::str::from_utf8_unchecked(std::slice::from_raw_parts(
            id as *const u8,
            len,
        )))
    };
    let (Some(modals), id) = (MODALS.get(), WORKSPACE.load(Ordering::Relaxed)) else {
        return;
    };
    if id == 0 {
        return;
    }
    let mut strings = [title, message];
    let name = "discord_desktop_app_api::workspace::Workspace";
    let target = match UPDATE_TRAMP.load(Ordering::Acquire) {
        0 => modals.update,
        tramp => tramp,
    };
    // SAFETY: update_entity leases the workspace and calls our closure with it and the app.
    unsafe {
        let update: extern "C-unwind" fn(
            *mut c_void,
            *const u64,
            *const u8,
            usize,
            *mut &'static str,
            *const CallbackVtable,
        ) = transmute(target);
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

unsafe extern "C-unwind" fn on_workspace(
    strings: *const [&'static str; 2],
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let (Some(modals), Some(layout)) = (MODALS.get(), CONFIRM.get()) else {
        return;
    };
    let mut body = [0u8; 0x100];
    let mut close = [0usize; 2];
    // SAFETY: the confirm body builder and the app API slot take these buffers and the leased workspace.
    unsafe {
        let [title, message] = *strings;
        match *layout {
            Confirm::Labels { cancel, variant } => {
                let (t, m, c) = (
                    SharedString::new(title),
                    SharedString::new(message),
                    SharedString::new("Close"),
                );
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let builder: extern "C" fn(*mut u8, *const SharedString, *const SharedString, *const SharedString) =
                        transmute(modals.builder);
                    builder(body.as_mut_ptr(), &t, &m, &c);
                }
                #[cfg(target_arch = "aarch64")]
                arm64::call_sret(
                    modals.builder,
                    body.as_mut_ptr(),
                    [
                        &t as *const SharedString as usize,
                        &m as *const SharedString as usize,
                        &c as *const SharedString as usize,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
                body[cancel] = 0xff;
                body[variant] = 0;
            }
            Confirm::Records {
                cancel_drop,
                payload_offset,
            } => {
                let records = [
                    IntlRecord::new("EQUICORD_INFO_TITLE", title),
                    IntlRecord::new("EQUICORD_INFO_BODY", message),
                    IntlRecord::new("EQUICORD_INFO_CLOSE", "Close"),
                ];
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let builder: extern "C" fn(*mut u8, *const IntlRecord, *const IntlRecord, *const IntlRecord) =
                        transmute(modals.builder);
                    builder(body.as_mut_ptr(), &records[0], &records[1], &records[2]);
                }
                #[cfg(target_arch = "aarch64")]
                arm64::call_sret(
                    modals.builder,
                    body.as_mut_ptr(),
                    [
                        &records[0] as *const IntlRecord as usize,
                        &records[1] as *const IntlRecord as usize,
                        &records[2] as *const IntlRecord as usize,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
                let drop: extern "C" fn(*mut u8) = transmute(cancel_drop);
                drop(body.as_mut_ptr().add(payload_offset));
                info_records(&mut body);
            }
        }
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(modals.api);
        let table = api(app);
        if table.is_null() {
            return;
        }
        let open: extern "C" fn(*mut c_void, *const u8, *mut Callback, *const CallbackVtable, *mut c_void) =
            transmute(table.add(modals.confirm).cast::<usize>().read());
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

unsafe extern "C-unwind" fn on_ask(
    action: *const usize,
    _event: *const c_void,
    _window: *mut c_void,
    app: *mut c_void,
) {
    // SAFETY: our GPUI closure captures a &'static Ask.
    update_workspace(app, unsafe { *action } as *mut c_void, &ASK_OPEN_CALLBACK);
}

// The confirm modal's body keeps the builder's Cancel and red confirm button.
unsafe extern "C-unwind" fn on_ask_workspace(
    ask: *const Ask,
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let (Some(modals), Some(layout)) = (MODALS.get(), CONFIRM.get()) else {
        return;
    };
    let mut body = [0u8; 0x100];
    let mut confirmed = [0usize; 2];
    // SAFETY: the confirm body builder and the app API slot take these buffers and the leased workspace.
    unsafe {
        let ask = &*ask;
        match layout {
            Confirm::Labels { .. } => {
                let (t, m, c) = (
                    SharedString::new(ask.title),
                    SharedString::new(ask.message),
                    SharedString::new(ask.confirm),
                );
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let builder: extern "C" fn(*mut u8, *const SharedString, *const SharedString, *const SharedString) =
                        transmute(modals.builder);
                    builder(body.as_mut_ptr(), &t, &m, &c);
                }
                #[cfg(target_arch = "aarch64")]
                arm64::call_sret(
                    modals.builder,
                    body.as_mut_ptr(),
                    [
                        &t as *const SharedString as usize,
                        &m as *const SharedString as usize,
                        &c as *const SharedString as usize,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
            }
            Confirm::Records { .. } => {
                let records = [
                    IntlRecord::new("EQUICORD_CONFIRM_TITLE", ask.title),
                    IntlRecord::new("EQUICORD_CONFIRM_BODY", ask.message),
                    IntlRecord::new("EQUICORD_CONFIRM_ACTION", ask.confirm),
                ];
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let builder: extern "C" fn(*mut u8, *const IntlRecord, *const IntlRecord, *const IntlRecord) =
                        transmute(modals.builder);
                    builder(body.as_mut_ptr(), &records[0], &records[1], &records[2]);
                }
                #[cfg(target_arch = "aarch64")]
                arm64::call_sret(
                    modals.builder,
                    body.as_mut_ptr(),
                    [
                        &records[0] as *const IntlRecord as usize,
                        &records[1] as *const IntlRecord as usize,
                        &records[2] as *const IntlRecord as usize,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
            }
        }
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(modals.api);
        let table = api(app);
        if table.is_null() {
            return;
        }
        let open: extern "C" fn(*mut c_void, *const u8, *mut Callback, *const CallbackVtable, *mut c_void) =
            transmute(table.add(modals.confirm).cast::<usize>().read());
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

unsafe extern "C-unwind" fn on_asked(action: *const usize, _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: our confirm callback captures one function pointer of this type.
    let action: fn() = unsafe { transmute(*action) };
    action();
}

fn info_records(body: &mut [u8; 0x100]) {
    body[..8].fill(0);
    body[CONFIRM_RECORDS_BODY - 8] = 0;
}

unsafe extern "C-unwind" fn on_close(_action: *const usize, _window: *mut c_void, _app: *mut c_void) {}

struct PluginConfirm {
    id: u64,
    owner: &'static str,
    title: &'static str,
    message: &'static str,
    confirm: &'static str,
}

static PLUGIN_CONFIRM_OPEN_CALLBACK: CallbackVtable = CallbackVtable::new(on_plugin_confirm_workspace as *const c_void);
static PLUGIN_CONFIRMED_CALLBACK: CallbackVtable = CallbackVtable::new(on_plugin_confirmed as *const c_void);

unsafe extern "C-unwind" fn on_plugin_confirm_workspace(
    req: *const PluginConfirm,
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let (Some(modals), Some(layout)) = (MODALS.get(), CONFIRM.get()) else {
        return;
    };
    let mut body = [0u8; 0x100];
    let mut confirmed = [0usize; 2];
    // SAFETY: the confirm body builder and the app API slot take these buffers and the leased workspace.
    unsafe {
        let req = &*req;
        match layout {
            Confirm::Labels { .. } => {
                let (t, m, c) = (
                    SharedString::new(req.title),
                    SharedString::new(req.message),
                    SharedString::new(req.confirm),
                );
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let builder: extern "C" fn(*mut u8, *const SharedString, *const SharedString, *const SharedString) =
                        transmute(modals.builder);
                    builder(body.as_mut_ptr(), &t, &m, &c);
                }
                #[cfg(target_arch = "aarch64")]
                arm64::call_sret(
                    modals.builder,
                    body.as_mut_ptr(),
                    [
                        &t as *const SharedString as usize,
                        &m as *const SharedString as usize,
                        &c as *const SharedString as usize,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
            }
            Confirm::Records { .. } => {
                let records = [
                    IntlRecord::new("EQUICORD_PLUGIN_CONFIRM_TITLE", req.title),
                    IntlRecord::new("EQUICORD_PLUGIN_CONFIRM_BODY", req.message),
                    IntlRecord::new("EQUICORD_PLUGIN_CONFIRM_ACTION", req.confirm),
                ];
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let builder: extern "C" fn(*mut u8, *const IntlRecord, *const IntlRecord, *const IntlRecord) =
                        transmute(modals.builder);
                    builder(body.as_mut_ptr(), &records[0], &records[1], &records[2]);
                }
                #[cfg(target_arch = "aarch64")]
                arm64::call_sret(
                    modals.builder,
                    body.as_mut_ptr(),
                    [
                        &records[0] as *const IntlRecord as usize,
                        &records[1] as *const IntlRecord as usize,
                        &records[2] as *const IntlRecord as usize,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
            }
        }
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(modals.api);
        let table = api(app);
        if table.is_null() {
            return;
        }
        let open: extern "C" fn(*mut c_void, *const u8, *mut Callback, *const CallbackVtable, *mut c_void) =
            transmute(table.add(modals.confirm).cast::<usize>().read());
        let action = [req.id as usize, req.owner.as_ptr() as usize, req.owner.len()];
        Gpui.callback(confirmed.as_mut_ptr().cast(), action, &PLUGIN_CONFIRMED_CALLBACK);
        open(
            workspace,
            body.as_ptr(),
            confirmed[0] as *mut Callback,
            &PLUGIN_CONFIRMED_CALLBACK,
            app,
        );
    }
}

unsafe extern "C-unwind" fn on_plugin_confirmed(action: *const [usize; 3], _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: action captures (id, owner_ptr, owner_len) where owner is a leaked &'static str.
    let (id, owner) = unsafe {
        let [id, ptr, len] = *action;
        (
            id as u64,
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(ptr as *const u8, len)),
        )
    };
    crate::bridge::dispatch_event(
        "equicord:modal-confirm",
        serde_json::json!({ "id": id, "owner": owner }),
    );
}

pub fn open_plugin_info(title: String, message: String) -> bool {
    // Phoenix's native Confirm dialog is non-scrollable and overflows behind buttons on long text.
    // Route multiline/long alerts through our scrollable GPUI View Modal instead.
    if (message.len() > 220 || message.lines().count() > 4)
        && crate::components::plugin_modal::open_scrollable_alert(title.clone(), message.clone())
    {
        return true;
    }
    if MODALS.get().is_none() || CONFIRM.get().is_none() || WORKSPACE.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let title: &'static str = Box::leak(title.into_boxed_str());
    let message: &'static str = Box::leak(message.into_boxed_str());
    crate::plugin_api::notifications::run_on_app(move |app| {
        let mut strings = [title, message];
        update_workspace(app, strings.as_mut_ptr().cast(), &OPEN_CALLBACK);
    })
}

pub fn open_plugin_confirm(id: u64, owner: String, title: String, message: String, confirm: String) -> bool {
    // Route plugin confirms through our GPUI View Modal so Cancel/Escape always triggers
    // `on_closed()` -> `equicord:modal-close` and never leaks JS `modalConfirmHandlers`.
    if crate::components::plugin_modal::open_scrollable_confirm(
        id,
        owner.clone(),
        title.clone(),
        message.clone(),
        confirm.clone(),
    ) {
        return true;
    }
    if MODALS.get().is_none() || CONFIRM.get().is_none() || WORKSPACE.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let req = PluginConfirm {
        id,
        owner: Box::leak(owner.into_boxed_str()),
        title: Box::leak(title.into_boxed_str()),
        message: Box::leak(message.into_boxed_str()),
        confirm: Box::leak(confirm.into_boxed_str()),
    };
    crate::plugin_api::notifications::run_on_app(move |app| {
        update_workspace(
            app,
            (&req as *const PluginConfirm).cast_mut().cast(),
            &PLUGIN_CONFIRM_OPEN_CALLBACK,
        );
    })
}

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    fn eq_call_pair(arg: *const [u64; 2], target: usize, out: *mut [u64; 2]);
}

// Calls a one argument function that returns a pair in rax:rdx.
#[cfg(all(target_arch = "x86_64", windows))]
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
#[cfg(all(target_arch = "x86_64", not(windows)))]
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
#[cfg(target_arch = "aarch64")]
unsafe fn eq_call_pair(arg: *const [u64; 2], target: usize, out: *mut [u64; 2]) {
    let pair = crate::utils::arm64::call_sret(target, std::ptr::null_mut(), [arg as usize, 0, 0, 0, 0, 0, 0, 0]);
    *out = [pair.0 as u64, pair.1 as u64];
}

unsafe extern "C-unwind" fn on_profile(
    action: *const usize,
    _event: *const c_void,
    window: *mut c_void,
    app: *mut c_void,
) {
    let mut data = [unsafe { *action }, window as usize];
    update_workspace(app, data.as_mut_ptr().cast(), &PROFILE_OPEN_CALLBACK);
}

unsafe extern "C-unwind" fn on_profile_workspace(
    data: *mut [usize; 2],
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    #[repr(C, align(16))]
    struct Buffer([u8; 0x100]);
    let Some(profile) = PROFILE.get() else { return };
    let Some(open) = api_slot(app, profile.slot) else {
        return;
    };
    let [user, window] = unsafe { *data };
    let (mut context, mut view) = (Buffer([0; 0x100]), Buffer([0; 0x100]));
    // SAFETY: what the profile card's View Full Profile does: an empty context, then
    // the slot in mode 0, which opens the profile and returns its view to drop.
    unsafe {
        #[cfg(not(target_arch = "aarch64"))]
        {
            let build: extern "C" fn(*mut u8, u8, *const u8) = transmute(profile.context);
            build(context.0.as_mut_ptr(), 0, std::ptr::null());
        }
        #[cfg(target_arch = "aarch64")]
        arm64::call_sret(profile.context, context.0.as_mut_ptr(), [0; 8]);
        context.0[profile.flag] = 1;
        #[cfg(not(target_arch = "aarch64"))]
        {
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
        }
        #[cfg(target_arch = "aarch64")]
        arm64::call_sret(
            open,
            view.0.as_mut_ptr(),
            [
                workspace as usize,
                context.0.as_ptr() as usize,
                user,
                0,
                0,
                0,
                window,
                app as usize,
            ],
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
    let found = profile_drop_in(&image, profile);
    image.release_tables();
    crate::utils::sys::release_memory_pressure();
    found
}

fn profile_drop_in(image: &Image, profile: &Profile) -> Option<usize> {
    if image.arm64 {
        let mut drops: Vec<usize> = callers(image, profile.wrapper)
            .into_iter()
            .filter_map(|at| {
                let start = image.function_start(at)?;
                let insns = decode_arm64(image, start, (at + 0x40).saturating_sub(start)).ok()?;
                let call = insns.iter().position(|&(pc, _)| pc == at)?;
                let sret = insns[..call].iter().rev().find_map(|&(_, ins)| match ins {
                    Ins::Add {
                        rd: 8,
                        rn,
                        imm,
                        flags: false,
                    } if rn == 29 || rn == 31 => Some((rn, imm)),
                    _ => None,
                })?;
                let after = &insns[call + 1..];
                let next = after.iter().position(|&(_, ins)| matches!(ins, Ins::Bl(_)))?;
                let option_guard = next == 3
                    && matches!(
                        (after[0].1, after[1].1),
                        (
                            Ins::Load {
                                rt,
                                rn,
                                offset,
                                size: 4,
                                mode: Addressing::Offset,
                                simd: false,
                            },
                            Ins::Cbz {
                                rt: crt,
                                nonzero: false,
                                ..
                            }
                        ) if rt == crt && (rn, offset) == sret
                    );
                if next == 0
                    || (!option_guard
                        && after[..next]
                            .iter()
                            .any(|&(_, ins)| matches!(ins, Ins::BCond { .. } | Ins::Cbz { .. } | Ins::Tbz { .. })))
                {
                    return None;
                }
                let matches_slot = matches!(
                    after[next - 1].1,
                    Ins::Add {
                        rd: 0,
                        rn,
                        imm,
                        flags: false,
                    } if (rn, imm) == sret
                );
                if !matches_slot {
                    return None;
                }
                let (pc, Ins::Bl(target)) = after[next] else {
                    return None;
                };
                unwrap_arm64_call(image, pc, target)
            })
            .collect();
        drops.sort_unstable();
        drops.dedup();
        let same_size = drops.first().and_then(|&first| {
            let (fs, fe) = image.function_bounds(first)?;
            drops
                .iter()
                .all(|&d| image.function_bounds(d).is_some_and(|(s, e)| e - s == fe - fs))
                .then_some(first)
        });
        if same_size.is_none() {
            crate::log("settings: profile view drop not found, opened profiles leak their view");
        }
        return same_size;
    }
    let (args, _) = abi(image);
    // Other callers pass the view on instead; the drop is the call whose first argument
    // `lea` names the same stack slot the wrapper returned into. Linux calls through the GOT.
    let mut drops: Vec<(bool, usize)> = image
        .callers(profile.wrapper)
        .into_iter()
        .filter(|&at| image.read(at, 1) != Some(&[0xE9][..]))
        .filter_map(|at| {
            let instructions = code_from(image, image.function_start(at)?, at + 0x40)?;
            let call = instructions.iter().position(|ins| ins.ip() as usize == at)?;
            let slot = |ins: &Instruction| {
                (ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == args[0])
                    .then(|| (ins.memory_base(), ins.memory_displacement64()))
            };
            let sret = instructions[..call].iter().rev().find_map(slot)?;
            let after = &instructions[call + 1..];
            let next = after.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
            if next == 0 || slot(&after[next - 1]) != Some(sret) {
                return None;
            }
            // Canary checks the view's tag before the drop, where older builds check it inside.
            let mut jumps = after[..next].iter().filter(|ins| ins.is_jcc_short_or_near());
            let guarded = match (jumps.next(), jumps.next()) {
                (None, _) => false,
                (Some(jump), None) if jump.mnemonic() == Mnemonic::Je => {
                    // Linux pops the stack arguments first.
                    let tag = after
                        .iter()
                        .find(|ins| !matches!(ins.mnemonic(), Mnemonic::Nop | Mnemonic::Add))?;
                    if tag.mnemonic() != Mnemonic::Cmp
                        || (tag.memory_base(), tag.memory_displacement64()) != sret
                        || tag.try_immediate(1).is_ok_and(|imm| imm != 0)
                    {
                        return None;
                    }
                    true
                }
                _ => return None,
            };
            let drop = *direct_calls(image, after[next].ip() as usize, after[next].len(), false)
                .ok()?
                .first()?;
            Some((guarded, drop))
        })
        .collect();
    drops.sort_unstable();
    drops.dedup();
    if drops.first().is_some_and(|&(guarded, _)| !guarded) {
        drops.retain(|&(guarded, _)| !guarded);
    }
    let [(_, drop)] = drops[..] else {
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

extern "C-unwind" fn detour_update_entity(
    app: *mut c_void,
    entity_id: *const u64,
    type_name: *const u8,
    type_len: usize,
    data: *mut c_void,
    vtable: *const CallbackVtable,
) {
    if type_len == WORKSPACE_TYPE.len() && !entity_id.is_null() && !type_name.is_null() {
        // SAFETY: `type_name` points to a valid UTF-8 type name of `type_len` bytes, and `entity_id`
        // points to a live GPUI `EntityId` (u64) passed to `App::update_entity`.
        unsafe {
            let slice = std::slice::from_raw_parts(type_name, type_len);
            if slice == WORKSPACE_TYPE.as_bytes() {
                let id = entity_id.read_unaligned();
                if id != 0 {
                    let prev = WORKSPACE.swap(id, Ordering::Relaxed);
                    if prev == 0 {
                        crate::log(&format!("modals: captured live Workspace entity id {id:#x}"));
                    }
                }
            }
        }
    }
    // SAFETY: Phoenix passes its &Entity, the type name as a &str and the closure's data.
    unsafe { crate::patches::open_channel::remember(entity_id, type_name, type_len, data.cast()) };
    let tramp = UPDATE_TRAMP.load(Ordering::Acquire);
    if tramp != 0 {
        struct BusyGuard;
        impl Drop for BusyGuard {
            fn drop(&mut self) {
                GPUI_BUSY_DEPTH.fetch_sub(1, Ordering::AcqRel);
            }
        }
        GPUI_BUSY_DEPTH.fetch_add(1, Ordering::AcqRel);
        let _busy = BusyGuard;
        // SAFETY: `tramp` is the relocated original `App::update_entity` entry point.
        unsafe {
            let orig: extern "C-unwind" fn(
                *mut c_void,
                *const u64,
                *const u8,
                usize,
                *mut c_void,
                *const CallbackVtable,
            ) = transmute(tramp);
            orig(app, entity_id, type_name, type_len, data, vtable);
        }
    }
}

fn update_workspace(app: *mut c_void, data: *mut c_void, vtable: &'static CallbackVtable) {
    let (Some(modals), id) = (MODALS.get(), WORKSPACE.load(Ordering::Relaxed)) else {
        return;
    };
    if id == 0 {
        return;
    }
    let target = match UPDATE_TRAMP.load(Ordering::Acquire) {
        0 => modals.update,
        tramp => tramp,
    };
    // SAFETY: update_entity leases the workspace and calls the closure with it and the app.
    unsafe {
        let update: extern "C-unwind" fn(
            *mut c_void,
            *const u64,
            *const u8,
            usize,
            *mut c_void,
            *const CallbackVtable,
        ) = transmute(target);
        update(app, &id, WORKSPACE_TYPE.as_ptr(), WORKSPACE_TYPE.len(), data, vtable);
    }
}

// Direct calls of target and, on Linux, calls through its GOT slot.
// On arm64, also expands calls through LLVM machine-outlined tail-call thunks (`b target`).
pub(super) fn callers(image: &Image, target: usize) -> Vec<usize> {
    if image.arm64 {
        let mut out = Vec::new();
        for at in image.call_refs(target) {
            let Ok(word) = decode_arm64(image, at, 4) else {
                continue;
            };
            match word.first().copied() {
                Some((_, Ins::Bl(_))) => out.push(at),
                Some((_, Ins::B(_))) => {
                    // Walk back across any short outlined prefix ending in `b target`.
                    for back in 0..10 {
                        let thunk = at.saturating_sub(back * 4);
                        if back > 0 {
                            let Ok(prev) = decode_arm64(image, thunk, 4) else {
                                break;
                            };
                            if matches!(
                                prev.first().map(|&(_, ins)| ins),
                                Some(
                                    Ins::Ret
                                        | Ins::B(_)
                                        | Ins::Bl(_)
                                        | Ins::Br(_)
                                        | Ins::Blr(_)
                                        | Ins::BCond { .. }
                                        | Ins::Cbz { .. }
                                        | Ins::Tbz { .. }
                                        | Ins::StorePair { rt: 29, rt2: 30, .. }
                                )
                            ) {
                                break;
                            }
                        }
                        for site in image.call_refs(thunk) {
                            if let Ok(insns) = decode_arm64(image, site, 4)
                                && matches!(insns.first(), Some((_, Ins::Bl(_))))
                                && unwrap_arm64_call(image, site, thunk) == Some(target)
                            {
                                out.push(site);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        out.sort_unstable();
        out.dedup();
        return out;
    }
    image.callers(target)
}

fn api_slot(app: *mut c_void, slot: usize) -> Option<usize> {
    // SAFETY: the getter returns null off the main thread or before the table is filled.
    unsafe {
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(MODALS.get()?.api);
        let table = api(app);
        (!table.is_null()).then(|| table.add(slot).cast::<usize>().read())
    }
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
#[derive(Debug, PartialEq)]
pub enum ViewRefusal {
    NotLocated,
    NoWorkspace,
    NotHooked,
    Busy,
    NotOpen,
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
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

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn queued(refused: crate::plugin_api::notifications::AppRefusal) -> ViewRefusal {
    match refused {
        crate::plugin_api::notifications::AppRefusal::NotHooked => ViewRefusal::NotHooked,
        crate::plugin_api::notifications::AppRefusal::Full => ViewRefusal::Busy,
    }
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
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
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub fn redraw_view() -> Result<(), ViewRefusal> {
    views_ready()?;
    if super::DISMISS.get().is_none() {
        return Err(ViewRefusal::NotLocated);
    }
    if !MODAL_OPEN.load(Ordering::Relaxed) || MODAL_VIEW.load(Ordering::Relaxed) == 0 {
        return Err(ViewRefusal::NotOpen);
    }
    crate::plugin_api::notifications::on_app(|app| {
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

#[allow(dead_code)]
pub fn open_view_modal(app: *mut c_void, name: &'static str, content: Content) -> bool {
    crate::components::settings::tabs::plugins::forget_rejected();
    if app.is_null() || VIEWS.get().is_none() || entity_read().is_none() {
        return false;
    }
    CURRENT_MODAL_SIZE.store(MODAL_SIZE_LG, Ordering::Relaxed);
    *SHOWN.lock().unwrap_or_else(|err| err.into_inner()) = Some((Cow::Borrowed(name), content));
    update_workspace(app, std::ptr::null_mut(), &OPEN_VIEW_CALLBACK);
    true
}

/// Opens a GPUI View Modal from any thread (via `notifications::run_on_app`), using `size`
/// (`MODAL_SIZE_SM`..`MODAL_SIZE_XL`). Works even before Settings has been opened.
pub fn open_custom_view_modal(name: impl Into<Cow<'static, str>>, size: u8, content: Content) -> bool {
    if VIEWS.get().is_none() || entity_read().is_none() || WORKSPACE.load(Ordering::Relaxed) == 0 {
        return false;
    }
    CURRENT_MODAL_SIZE.store(size.min(MODAL_SIZE_XL), Ordering::Relaxed);
    *SHOWN.lock().unwrap_or_else(|err| err.into_inner()) = Some((name.into(), content));
    crate::plugin_api::notifications::run_on_app(move |app| {
        update_workspace(app, std::ptr::null_mut(), &OPEN_VIEW_CALLBACK);
    })
}

pub fn set_view_modal_meta(name: impl Into<Cow<'static, str>>, size: Option<u8>) {
    if let Some(s) = size {
        CURRENT_MODAL_SIZE.store(s.min(MODAL_SIZE_XL), Ordering::Relaxed);
    }
    let mut guard = SHOWN.lock().unwrap_or_else(|err| err.into_inner());
    if let Some((shown, _)) = guard.as_mut() {
        *shown = name.into();
    }
}

pub fn close_view_modal() -> bool {
    if VIEWS.get().is_none() || WORKSPACE.load(Ordering::Relaxed) == 0 {
        return false;
    }
    crate::plugin_api::notifications::run_on_app(move |app| {
        update_workspace(app, std::ptr::null_mut(), &CLOSE_VIEW_CALLBACK);
    })
}

/// Fallback when Settings hasn't been visited yet: read `EntityMap::entity_ref_counts` (`Arc<RwLock<EntityRefCounts>>`)
/// at `app + entities_offset + 0x40` and verify the exact invariants `WeakEntity::upgrade` checks for `WORKSPACE`.
unsafe fn synthesize_weak_workspace(app: *mut c_void) -> Option<[u8; 0x20]> {
    let ws = WORKSPACE.load(Ordering::Relaxed);
    if app.is_null() || ws == 0 {
        return None;
    }
    let entities_off = entity_read()?.lookup.entities;
    let cand = unsafe {
        (app as *const u8)
            .add(entities_off + 0x40)
            .cast::<usize>()
            .read_unaligned()
    };
    if cand < 0x1000_0000 || (cand & 7) != 0 || cand == usize::MAX {
        return None;
    }
    let generation = ws as u32;
    let slot = (ws >> 32) as usize;
    let ptr = cand as *const usize;
    // ArcInner<RwLock<EntityRefCounts>>: [strong, weak, rwlock_state, pad, vec_ptr, vec_len, ...]
    let strong = unsafe { ptr.read_unaligned() };
    let weak_cnt = unsafe { ptr.add(1).read_unaligned() };
    if strong == 0 || strong > 1_000_000 || weak_cnt == 0 || weak_cnt > 1_000_000 {
        return None;
    }
    // parking_lot::RawRwLock bit layout (verified against Phoenix's WeakEntity::upgrade):
    // bit 1 (0x2) = WRITERS_PARKED_BIT, bit 3 (0x8) = WRITER_BIT, bit 4+ (0x10) = ONE_READER.
    const WRITER_PARKED_BIT: usize = 0x2;
    const WRITER_BIT: usize = 0x8;
    const WRITER_MASK: usize = WRITER_BIT | WRITER_PARKED_BIT;
    const ONE_READER: usize = 0x10;
    const UNLOCK_SLOW_MASK: usize = !0xd;
    const UNLOCK_SLOW_MATCH: usize = ONE_READER | WRITER_PARKED_BIT;

    struct RwReadGuard<'a> {
        lock: &'a AtomicUsize,
        unlock_slow: usize,
    }
    impl Drop for RwReadGuard<'_> {
        fn drop(&mut self) {
            let prev = self.lock.fetch_sub(ONE_READER, Ordering::Release);
            if (prev & UNLOCK_SLOW_MASK) == UNLOCK_SLOW_MATCH {
                // SAFETY: `unlock_slow` is Phoenix's `RawRwLock::unlock_shared_slow`, resolved
                // from `WeakEntity::upgrade`; pass `force_fair = false` (0) as second arg which
                // is harmlessly ignored if the host compiled a 1-arg specialization.
                unsafe {
                    let unlock: extern "C-unwind" fn(*const AtomicUsize, u8) = transmute(self.unlock_slow);
                    unlock(self.lock as *const AtomicUsize, 0);
                }
            }
        }
    }

    let rwlock = unsafe { &*ptr.add(2).cast::<AtomicUsize>() };
    let _read_guard = if let Some(unlock_slow) = VIEWS.get().and_then(|v| v.unlock_shared_slow) {
        let mut state = rwlock.load(Ordering::Relaxed);
        let mut acquired = false;
        for _ in 0..8 {
            if (state & WRITER_MASK) != 0 {
                return None;
            }
            let next = state.checked_add(ONE_READER)?;
            match rwlock.compare_exchange_weak(state, next, Ordering::Acquire, Ordering::Relaxed) {
                Ok(_) => {
                    acquired = true;
                    break;
                }
                Err(actual) => state = actual,
            }
        }
        if !acquired {
            return None;
        }
        Some(RwReadGuard {
            lock: rwlock,
            unlock_slow,
        })
    } else {
        // Without `unlock_shared_slow`, never mutate the lock word (avoiding stuck
        // WRITER_PARKED_BIT deadlocks); verify no writer holds or is parked read-only.
        if (rwlock.load(Ordering::Acquire) & WRITER_MASK) != 0 {
            return None;
        }
        None
    };
    let vec_ptr = unsafe { ptr.add(4).read_unaligned() };
    let vec_len = unsafe { ptr.add(5).read_unaligned() };
    if vec_ptr < 0x1000_0000 || (vec_ptr & 7) != 0 || vec_len <= slot || vec_len > 10_000_000 {
        return None;
    }
    let entry = unsafe { (vec_ptr as *const u8).add(slot * 16) };
    let ent_strong = unsafe { entry.cast::<usize>().read_unaligned() };
    let ent_gen = unsafe { entry.add(8).cast::<u32>().read_unaligned() };
    if ent_gen != generation || ent_strong == 0 || ent_strong >= 100_000 {
        return None;
    }
    let mut out = [0u8; 0x20];
    out[0..8].copy_from_slice(&ws.to_le_bytes());
    out[8..16].copy_from_slice(&(cand as u64).to_le_bytes());
    Some(out)
}

unsafe extern "C-unwind" fn on_view(
    action: *const [usize; 3],
    _event: *const c_void,
    _window: *mut c_void,
    app: *mut c_void,
) {
    // SAFETY: our GPUI closure captures a content builder and the &'static str it is called with.
    unsafe {
        let [content, name, len] = *action;
        let name = std::str::from_utf8_unchecked(std::slice::from_raw_parts(name as *const u8, len));
        CURRENT_MODAL_SIZE.store(MODAL_SIZE_LG, Ordering::Relaxed);
        *SHOWN.lock().unwrap_or_else(|err| err.into_inner()) =
            Some((Cow::Borrowed(name), transmute::<usize, Content>(content)));
    }
    update_workspace(app, std::ptr::null_mut(), &OPEN_VIEW_CALLBACK);
}

unsafe extern "C-unwind" fn on_open_view(
    _data: *mut c_void,
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let views = VIEWS.get().unwrap();
    let Some(open) = api_slot(app, views.open) else { return };
    let mut weak = *WEAK.lock().unwrap_or_else(|err| err.into_inner());
    if weak[..16].iter().all(|&b| b == 0) {
        // Use a transient synthesized handle without clobbering `WEAK`, so the real
        // Settings-captured handle (with valid `TypeId`) always wins once visited.
        if let Some(synth) = unsafe { synthesize_weak_workspace(app) } {
            weak = synth;
        } else {
            return;
        }
    }
    // AnyView: the strong entity handle, our render fn, then the type name.
    let mut view = [0usize; 7];
    // SAFETY: upgrade writes an Option<AnyEntity>, a zero first word is None. The
    // modal takes ownership of the strong handle and drops it when it closes.
    unsafe {
        #[cfg(not(target_arch = "aarch64"))]
        {
            let upgrade: extern "C" fn(*mut usize, *const [u8; 0x20]) = transmute(views.upgrade);
            upgrade(view.as_mut_ptr(), &weak);
        }
        #[cfg(target_arch = "aarch64")]
        arm64::call_sret(
            views.upgrade,
            view.as_mut_ptr().cast(),
            [&weak as *const [u8; 0x20] as usize, 0, 0, 0, 0, 0, 0, 0],
        );
        if view[0] == 0 {
            return;
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            view[4] = render_view as *const () as usize;
        }
        #[cfg(target_arch = "aarch64")]
        {
            view[4] = eq_render_view_entry as *const () as usize;
        }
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

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_render_view_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_render_view_entry",
    ".p2align 2",
    "_eq_render_view_entry:",
    "    mov x3, x8",
    "    b _eq_render_view_arm64",
);

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
unsafe extern "C-unwind" fn eq_render_view_arm64(
    view: *const u8,
    window: *mut c_void,
    app: *mut c_void,
    sret: *mut u8,
) {
    render_view(sret, view, window, app);
}

unsafe extern "C-unwind" fn render_view(
    sret: *mut u8,
    view: *const u8,
    window: *mut c_void,
    _app: *mut c_void,
) -> *mut u8 {
    struct RenderCtxGuard;
    impl Drop for RenderCtxGuard {
        fn drop(&mut self) {
            RENDER_APP.store(0, Ordering::Relaxed);
            RENDER_WINDOW.store(0, Ordering::Relaxed);
        }
    }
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
    let (name, content) = SHOWN
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .unwrap_or((Cow::Borrowed(""), |g, _| g.div()));
    let mut modal = ModalBuffer([0; 0x400]);
    let mut built = ModalBuffer([0; 0x400]);
    RENDER_APP.store(_app as usize, Ordering::Relaxed);
    RENDER_WINDOW.store(window as usize, Ordering::Relaxed);
    let _render_guard = RenderCtxGuard;
    let mut body = super::render_with_app(_app, || Gpui.block_presses_behind(content(&Gpui, &name)));
    drop(_render_guard);
    // SAFETY: the Modal builders move their inputs; both buffers fit the Modal.
    unsafe {
        let title = SharedString::owned(&name);
        #[cfg(not(target_arch = "aarch64"))]
        {
            let new: extern "C" fn(*mut u8, *const SharedString) = transmute(views.modal_new);
            new(modal.0.as_mut_ptr(), &title);
        }
        #[cfg(target_arch = "aarch64")]
        arm64::call_sret(
            views.modal_new,
            modal.0.as_mut_ptr(),
            [&title as *const SharedString as usize, 0, 0, 0, 0, 0, 0, 0],
        );
        if let Some(offset) = views.size_offset {
            modal.0[offset] = CURRENT_MODAL_SIZE.load(Ordering::Relaxed);
        }
        Gpui.callback(modal.0.as_mut_ptr().add(views.on_close), [0; 3], &VIEW_CLOSE_CALLBACK);
        #[cfg(not(target_arch = "aarch64"))]
        {
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(views.modal_child);
            child(built.0.as_mut_ptr(), modal.0.as_mut_ptr(), body.0.as_mut_ptr());
            let into_any: extern "C" fn(*mut u8, *mut u8) = transmute(views.modal_any);
            into_any(sret, built.0.as_mut_ptr());
        }
        #[cfg(target_arch = "aarch64")]
        {
            arm64::call_sret(
                views.modal_child,
                built.0.as_mut_ptr(),
                [
                    modal.0.as_mut_ptr() as usize,
                    body.0.as_mut_ptr() as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
            arm64::call_sret(
                views.modal_any,
                sret,
                [built.0.as_mut_ptr() as usize, 0, 0, 0, 0, 0, 0, 0],
            );
        }
    }
    sret
}

unsafe extern "C-unwind" fn on_view_close(_action: *const usize, _window: *mut c_void, app: *mut c_void) {
    update_workspace(app, std::ptr::null_mut(), &CLOSE_VIEW_CALLBACK);
}

unsafe extern "C-unwind" fn on_close_view(
    _data: *mut c_void,
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let Some(close) = api_slot(app, VIEWS.get().unwrap().close) else {
        return;
    };
    // SAFETY: the close slot takes the leased api Workspace and the app.
    let close: extern "C" fn(*mut c_void, *mut c_void) = unsafe { transmute(close) };
    close(workspace, app);
    MODAL_OPEN.store(false, Ordering::Relaxed);
    crate::components::plugin_modal::on_closed();
}

// ASM: the host key thunk is `call reader; mov rcx, rax; add rsp; jmp leaf`, the leaf loads two Workspace fields and jumps to the rax:rdx key helper.
fn prepare_scope(image: &Image) -> Result<usize, String> {
    if image.arm64 {
        return prepare_scope_arm64(image);
    }
    let (args, _) = abi(image);
    let mut readers: Vec<usize> = image
        .find(WORKSPACE_TYPE.as_bytes())
        .into_iter()
        .flat_map(|name| image.lea_refs(name))
        .filter_map(|site| image.function_start(site))
        .collect();
    readers.sort_unstable();
    readers.dedup();
    choose(readers, Survivors::One, |reader| {
        let lookup = *direct_calls(image, reader, 0x24, false)?
            .first()
            .ok_or("no entity lookup")?;
        let loads = |at: u64, size: MemorySize| {
            move |ins: &Instruction| {
                ins.mnemonic() == Mnemonic::Mov
                    && ins.memory_base() == args[0]
                    && ins.memory_index() == Register::None
                    && ins.memory_displacement64() == at
                    && ins.memory_size() == size
            }
        };
        let reads_app_and_id = |head: &[Instruction]| {
            let id = head.iter().any(loads(8, MemorySize::UInt64))
                || (head.iter().any(loads(8, MemorySize::UInt32)) && head.iter().any(loads(12, MemorySize::UInt32)));
            head.iter().any(loads(0, MemorySize::UInt64)) && id
        };
        let reader_head: Vec<_> = code(image, reader, 0x24)?
            .into_iter()
            .take_while(|ins| !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp | Mnemonic::Ret))
            .collect();
        let lookup_head: Vec<_> = code(image, lookup, 0x20)?
            .into_iter()
            .take_while(|ins| !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp | Mnemonic::Ret))
            .collect();
        if !reads_app_and_id(&reader_head) && !reads_app_and_id(&lookup_head) {
            return Err(format!("{lookup:#x} does not read an app and an entity id"));
        }
        choose(callers(image, reader), Survivors::One, |site| {
            host_key_thunk(image, site, args)
        })
        .named("host key thunk")
    })
    .named("workspace host key fn")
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
        // Canary inlines the helper into the leaf.
        [_, load, field, call, ..] | [_, _, load, field, call, ..]
            if load.mnemonic() == Mnemonic::Mov
                && load.memory_base() == args[0]
                && field.mnemonic() == Mnemonic::Add
                && field.op0_register() == args[0]
                && call.mnemonic() == Mnemonic::Call =>
        {
            Some(leaf)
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
    let used = callers(image, start).into_iter().any(|caller| {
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

fn prepare_scope_arm64(image: &Image) -> Result<usize, String> {
    let mut readers: Vec<usize> = image
        .find(WORKSPACE_TYPE.as_bytes())
        .into_iter()
        .flat_map(|name| image.lea_refs(name))
        .filter_map(|site| image.function_start(site))
        .collect();
    readers.sort_unstable();
    readers.dedup();
    let reads_pair = |func: usize| -> bool {
        let check_body = |addr: usize, len: usize| -> bool {
            let Ok(insns) = decode_arm64(image, addr, len) else {
                return false;
            };
            let mut has0 = false;
            let mut has8 = false;
            for &(_, ins) in &insns {
                match ins {
                    Ins::Load {
                        rn: 0,
                        offset: 0,
                        size: 8,
                        simd: false,
                        ..
                    } => has0 = true,
                    Ins::Load {
                        rn: 0,
                        offset: 8,
                        size: 8 | 4,
                        simd: false,
                        ..
                    }
                    | Ins::LoadPair {
                        rn: 0,
                        offset: 8,
                        simd: false,
                        ..
                    } => has8 = true,
                    Ins::LoadPair {
                        rn: 0,
                        offset: 0,
                        size: 8,
                        simd: false,
                        ..
                    } => {
                        has0 = true;
                        has8 = true;
                    }
                    Ins::Bl(_) | Ins::B(_) | Ins::Ret => break,
                    _ => {}
                }
            }
            has0 && has8
        };
        if check_body(func, 0x30) {
            return true;
        }
        decode_arm64(image, func, 0x24).ok().is_some_and(|insns| {
            insns.iter().any(|&(_, ins)| match ins {
                Ins::Bl(helper) => check_body(helper, 0x20),
                _ => false,
            })
        })
    };
    choose(readers, Survivors::One, |reader| {
        let lookup = *direct_calls(image, reader, 0x34, false)?
            .first()
            .ok_or("no entity lookup")?;
        if !reads_pair(reader) && !reads_pair(lookup) {
            return Err(format!("{lookup:#x} does not read an app and an entity id"));
        }
        choose(callers(image, reader), Survivors::One, |site| {
            host_key_thunk_arm64(image, site)
        })
        .named("host key thunk")
    })
    .named("workspace host key fn")
}

fn host_key_thunk_arm64(image: &Image, site: usize) -> Result<usize, String> {
    let start = image.function_start(site).ok_or("thunk outside a function")?;
    if site - start > 16 {
        return Err(format!("{site:#x} is not a read then jump thunk"));
    }
    let thunk = decode_arm64(image, start, (site + 16) - start)?;
    let call = thunk
        .iter()
        .position(|&(pc, _)| pc == site)
        .ok_or("thunk call not decoded")?;
    let leaf = match &thunk[call..] {
        [_, (_, Ins::LoadPair { rt: 29, rt2: 30, .. }), (_, Ins::B(leaf)), ..] if call <= 2 => *leaf,
        _ => return Err(format!("{site:#x} is not a read then jump thunk")),
    };
    let leaf_code = decode_arm64(image, leaf, 0x34)?;
    let pair = match leaf_code.as_slice() {
        [
            (
                _,
                Ins::Load {
                    rt,
                    rn: 0,
                    size: 8,
                    simd: false,
                    ..
                },
            ),
            (
                _,
                Ins::Add {
                    rd: 1,
                    rn: 0,
                    flags: false,
                    ..
                },
            ),
            (_, Ins::MovReg { rd: 0, rm }),
            (_, Ins::B(helper)),
            ..,
        ] if rm == rt => decode_arm64(image, *helper, 0x30)?
            .into_iter()
            .take_while(|&(_, ins)| !matches!(ins, Ins::Ret))
            .any(|(_, ins)| matches!(ins, Ins::MovReg { rd: 1, rm: 0 })),
        _ => {
            // Inlined pair return: `ldr xS, [x0, #..]; add x0, x0, #..; bl _; mov x1, x0; mov x0, xS`, newer builds
            // call twice.
            let calls = leaf_code
                .iter()
                .take_while(|(_, ins)| !matches!(ins, Ins::Ret))
                .filter(|(_, ins)| matches!(ins, Ins::Bl(_)))
                .count();
            leaf_code.windows(calls + 4).any(|w| {
                matches!(
                    (w[0].1, w[1].1, w[2].1, w[calls + 1].1, w[calls + 2].1, w[calls + 3].1),
                    (
                        Ins::Load {
                            rt,
                            rn: 0,
                            size: 8,
                            simd: false,
                            ..
                        },
                        Ins::Add {
                            rd: 0,
                            rn: 0,
                            flags: false,
                            ..
                        },
                        Ins::Bl(_),
                        Ins::Bl(_),
                        Ins::MovReg { rd: 1, rm: 0 },
                        Ins::MovReg { rd: 0, rm },
                    ) if rm == rt
                )
            })
        }
    };
    if !pair {
        return Err(format!("{leaf:#x} is not a Workspace field leaf returning a pair"));
    }
    let used = callers(image, start).into_iter().any(|caller| {
        decode_arm64(image, caller, 0x1c).is_ok_and(|after| {
            after.iter().skip(1).take(5).any(|&(_, ins)| match ins {
                Ins::MovReg { rm: 1, .. }
                | Ins::Store { rt: 1, .. }
                | Ins::StorePair { rt: 1, .. }
                | Ins::StorePair { rt2: 1, .. } => true,
                Ins::Bl(helper) => decode_arm64(image, helper, 0x18).is_ok_and(|h| {
                    h.iter()
                        .take_while(|&&(_, hi)| !matches!(hi, Ins::Ret))
                        .any(|&(_, hi)| {
                            matches!(
                                hi,
                                Ins::MovReg { rm: 1, .. }
                                    | Ins::Store { rt: 1, .. }
                                    | Ins::StorePair { rt: 1, .. }
                                    | Ins::StorePair { rt2: 1, .. }
                            )
                        })
                }),
                _ => false,
            })
        })
    });
    if !used {
        return Err(format!("no caller of {start:#x} reads the second word of the key"));
    }
    Ok(start)
}

fn prepare_avatars(image: &Image) -> Result<Avatars, String> {
    if image.arm64 {
        return prepare_avatars_arm64(image);
    }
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
    let (Some(&(_, new)), [_, setters @ ..]) = (before.last(), after.as_slice()) else {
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
            (copy[0].mnemonic() == Mnemonic::Mov
                && copy[0].op0_register() == args32[2]
                && copy[0].op1_kind() == OpKind::Immediate32
                && copy[1..].iter().any(|ins| ins.mnemonic() == Mnemonic::Call))
            .then(|| copy[0].immediate32() as usize)
        })
    };
    let (from_string, flag, source, avatar_len) = setters
        .windows(4)
        .find_map(|calls| Some((calls[0].1, calls[2].1, calls[3].1, copied_len(calls[3].1)?)))
        .ok_or("Avatar size missing from its source setter")?;
    if size >= avatar_len || avatar_len > size_of::<AvatarBuffer>() {
        return Err(format!(
            "Avatar is 0x{avatar_len:x} bytes with its size index at 0x{size:x}, expected at most 0x{:x}",
            size_of::<AvatarBuffer>()
        ));
    }
    let url = crate::api::users::avatar_url_builder(image)?;
    let options = callers(image, url).into_iter().any(|site| {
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
        .find(b"call for an ended sign-in; using its connection")
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
        .filter_map(|site| image.function_start(site))
        .collect();
    sessions.dedup();
    let [session] = sessions[..] else {
        return Err(format!("session_lookup not unique ({} matches)", sessions.len()));
    };
    Ok(Avatars {
        session,
        url,
        image: from_string,
        image_flag: flag,
        new,
        source,
        into_any,
        size,
    })
}

fn prepare_avatars_arm64(image: &Image) -> Result<Avatars, String> {
    let site = anchor(image, b"a11y-preview-status")?;
    let (start, end) = image.function_bounds(site).ok_or("avatar preview function missing")?;
    let (before, after): (Vec<_>, Vec<_>) = decode_arm64(image, start, end - start)?
        .into_iter()
        .filter_map(|(pc, ins)| match ins {
            Ins::Bl(target) => unwrap_arm64_call(image, pc, target).map(|real| (pc, real)),
            _ => None,
        })
        .filter(|&(_, target)| !(start..end).contains(&target))
        .partition(|&(at, _)| at < site);
    let (Some(&(_, new)), [_, (_, from_string), setters @ ..]) = (before.last(), after.as_slice()) else {
        return Err("avatar preview calls missing".to_owned());
    };
    // Avatar::new sets the ring (none) and the size index (3, 32px) with `add xA, xBase, #off; mov wB, #0x3ff; strh wB, [xA]`
    // or `mov wB, #0x3ff; strh wB, [xBase, #off]`.
    let new_insns = decode_arm64(image, new, 0x100)?;
    let mut add_bases: [Option<usize>; 32] = [None; 32];
    let mut imm_0x3ff: [bool; 32] = [false; 32];
    let mut size = None;
    for &(_, ins) in &new_insns {
        match ins {
            Ins::Add {
                rd,
                rn,
                imm,
                flags: false,
            } if rd < 31 && rn < 29 && imm > 0 => {
                add_bases[usize::from(rd)] = Some(imm as usize);
                imm_0x3ff[usize::from(rd)] = false;
            }
            Ins::Mov { rd, imm } if rd < 31 => {
                imm_0x3ff[usize::from(rd)] = imm == 0x3ff;
                add_bases[usize::from(rd)] = None;
            }
            Ins::Store {
                rt,
                rn,
                offset,
                size: 2,
                mode: Addressing::Offset,
                simd: false,
            } if rt < 31 && imm_0x3ff[usize::from(rt)] => {
                if offset > 0 && rn < 29 {
                    size = Some(offset as usize + 1);
                    break;
                }
                if offset == 0
                    && let Some(base_off) = add_bases[usize::from(rn)]
                {
                    size = Some(base_off + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let size = size.ok_or("Avatar size field missing")?;

    let name = b"mana_gpui::components::avatar::Avatar";
    let mut converts: Vec<usize> = after
        .iter()
        .map(|&(_, target)| target)
        .filter(|&at| {
            decode_arm64(image, at, 0xc0).is_ok_and(|body| {
                body.windows(2).any(|pair| {
                    let [
                        (_, Ins::Adrp { rd, page }),
                        (
                            _,
                            Ins::Add {
                                rn, imm, flags: false, ..
                            },
                        ),
                    ] = pair
                    else {
                        return false;
                    };
                    rn == rd && *imm >= 0 && image.read(page.wrapping_add(*imm as usize), name.len()) == Some(&name[..])
                })
            })
        })
        .collect();
    converts.sort_unstable();
    converts.dedup();
    let [into_any] = converts.as_slice() else {
        return Err(format!(
            "Avatar into AnyElement not unique ({} matches)",
            converts.len()
        ));
    };
    let into_any = *into_any;

    let copied_len = |setter: usize| -> Option<usize> {
        let insns = decode_arm64(image, setter, 0x100).ok()?;
        let find_w2 = |code: &[(usize, Ins)]| -> Option<usize> {
            code.windows(6).find_map(|w| {
                let (_, Ins::Mov { rd: 2, imm }) = w[0] else {
                    return None;
                };
                w[1..]
                    .iter()
                    .any(|&(_, ins)| matches!(ins, Ins::Bl(_) | Ins::B(_)))
                    .then_some(imm as usize)
            })
        };
        if let Some(len) = find_w2(&insns) {
            return Some(len);
        }
        insns.iter().find_map(|&(_, ins)| match ins {
            Ins::Bl(helper) | Ins::B(helper) => decode_arm64(image, helper, 0x24).ok().and_then(|h| find_w2(&h)),
            _ => None,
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
    let one_bits = 1.0f32.to_bits() as u64;
    let options = callers(image, url).into_iter().any(|site| {
        let Some(start) = image.function_start(site) else {
            return false;
        };
        let Ok(before) = decode_arm64(image, start, site - start) else {
            return false;
        };
        let near = &before[before.len().saturating_sub(16)..];
        // Collect instructions from `near` plus any tiny outlined helper it calls.
        let mut flat = Vec::new();
        for &(_, ins) in near {
            if let Ins::Bl(helper) = ins {
                if let Ok(h) = decode_arm64(image, helper, 0x24) {
                    for &(_, hi) in &h {
                        if matches!(hi, Ins::Ret | Ins::B(_)) {
                            break;
                        }
                        flat.push(hi);
                    }
                }
            } else {
                flat.push(ins);
            }
        }
        let mut scale_base_off = None;
        let mut one_regs = Vec::new();
        for &ins in &flat {
            match ins {
                Ins::Mov { rd, imm } if imm == one_bits => one_regs.push(rd),
                Ins::Store {
                    rt,
                    rn,
                    offset,
                    size: 4,
                    mode: Addressing::Offset,
                    simd: false,
                } if one_regs.contains(&rt) && offset >= 4 => {
                    scale_base_off = Some((rn, offset - 4));
                }
                Ins::StorePair {
                    rt2,
                    rn,
                    offset,
                    size: 4,
                    mode: Addressing::Offset,
                    simd: false,
                    ..
                } if one_regs.contains(&rt2) && offset >= 0 => {
                    scale_base_off = Some((rn, offset));
                }
                _ => {}
            }
        }
        let Some((base, off)) = scale_base_off else {
            return false;
        };
        flat.iter().any(|&ins| {
            matches!(
                ins,
                Ins::Store {
                    rn,
                    offset,
                    size: 2,
                    mode: Addressing::Offset,
                    simd: false,
                    ..
                } if rn == base && offset == off + 8
            )
        })
    });
    if !options {
        return Err("avatar url options changed".to_owned());
    }

    let mut sessions: Vec<usize> = image
        .find(b"call for an ended sign-in; using its connection")
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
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
// reads it right after the getter.
fn prepare_profile(image: &Image, api: usize) -> Result<Profile, String> {
    let found = image
        .choose_site_in_file(&[b"nav/profile/render.rs"], 47, Survivors::One, |site| {
            profile_at(image, api, site)
        })
        .named("profile card");
    if found.is_ok() {
        return found;
    }
    let mut cards: Vec<usize> = image
        .find(b"View Full Profile")
        .into_iter()
        .flat_map(|text| image.lea_refs(text))
        .filter_map(|site| {
            let start = image.function_start(site)?;
            direct_calls(image, start, site - start, false).ok()
        })
        .flat_map(|calls| calls.into_iter().rev().take(4))
        .collect();
    cards.sort_unstable();
    cards.dedup();
    choose(cards, Survivors::One, |card| profile_from_card(image, api, card)).named("profile card")
}

fn profile_at(image: &Image, api: usize, site: usize) -> Result<Profile, String> {
    let calls = direct_calls(image, site, 0x50, false)?;
    let [_, card, ..] = calls.as_slice() else {
        return Err("profile card calls missing".to_owned());
    };
    profile_from_card(image, api, *card)
}

fn profile_from_card(image: &Image, api: usize, card: usize) -> Result<Profile, String> {
    if image.arm64 {
        return profile_from_card_arm64(image, api, card);
    }
    let [context] = direct_calls(image, card, 0x80, true)?[..] else {
        return Err("profile context missing".to_owned());
    };
    let (args, _) = abi(image);
    let body = code(image, context, 0x300)?;
    let store = |ins: &Instruction| {
        ins.op0_kind() == OpKind::Memory && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
    };
    let clears = |ins: &Instruction| {
        store(ins)
            && match ins.mnemonic() {
                Mnemonic::Mov => matches!(ins.op1_kind(), OpKind::Immediate8 | OpKind::Immediate16),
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
    let mut wrappers: Vec<usize> = callers(image, context)
        .into_iter()
        .filter_map(|at| direct_calls(image, at, 0x40, true).ok()?.get(1).copied())
        .chain(
            callers(image, api)
                .into_iter()
                .filter_map(|at| image.function_start(at))
                .filter(|&wrapper| tests_context(wrapper)),
        )
        .collect();
    wrappers.sort_unstable();
    wrappers.dedup();
    let (wrapper, slot) = choose(wrappers, Survivors::One, |wrapper| {
        profile_slot(image, api, wrapper, args)
    })
    .named("profile card wrapper")?;
    if slot > 0x4000 || flag >= 0x58 {
        return Err("profile layout changed".to_owned());
    }
    Ok(Profile {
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

fn profile_from_card_arm64(image: &Image, api: usize, card: usize) -> Result<Profile, String> {
    let [context, ..] = direct_calls(image, card, 0x80, true)?[..] else {
        return Err("profile context missing".to_owned());
    };
    let body = decode_arm64(image, context, 0x300)?;
    let flag = body
        .windows(2)
        .find_map(|pair| {
            let [
                (
                    _,
                    Ins::Store {
                        rt: r0,
                        rn: b0,
                        offset: o0,
                        size: 1,
                        mode: Addressing::Offset,
                        simd: false,
                    },
                ),
                (
                    _,
                    Ins::Store {
                        rt: 31,
                        rn: b1,
                        offset: o1,
                        size: 1 | 2,
                        mode: Addressing::Offset,
                        simd: false,
                    },
                ),
            ] = pair
            else {
                return None;
            };
            (*r0 < 31 && *b0 < 29 && *b1 == *b0 && *o0 >= 0 && *o1 > *o0).then_some(*o1 as usize)
        })
        .ok_or("profile context flag missing")?;
    let tests_context = |wrapper: usize| {
        decode_arm64(image, wrapper, 0x30).is_ok_and(|head| {
            head.windows(2).any(|w| {
                matches!(
                    w,
                    [(_, Ins::Load {
                        rt,
                        rn: 0,
                        offset,
                        size: 1,
                        mode: Addressing::Offset,
                        simd: false,
                    }), (_, Ins::Cbz {
                        rt: crt,
                        nonzero: true,
                        ..
                    })] if *rt == *crt && *offset as usize == flag + 1
                )
            })
        })
    };
    let mut wrappers: Vec<usize> = callers(image, context)
        .into_iter()
        .filter_map(|at| direct_calls(image, at, 0x40, true).ok()?.get(1).copied())
        .chain(
            callers(image, api)
                .into_iter()
                .filter_map(|at| image.function_start(at))
                .filter(|&wrapper| tests_context(wrapper)),
        )
        .collect();
    wrappers.sort_unstable();
    wrappers.dedup();
    let (wrapper, slot) = choose(wrappers, Survivors::One, |wrapper| {
        profile_slot_arm64(image, api, wrapper)
    })
    .named("profile card wrapper")?;
    if slot > 0x4000 || flag >= 0x58 {
        return Err("profile layout changed".to_owned());
    }
    Ok(Profile {
        slot,
        context,
        flag,
        wrapper,
        image: (image.base, image.size),
    })
}

fn profile_slot_arm64(image: &Image, api: usize, wrapper: usize) -> Result<(usize, usize), String> {
    let insns = decode_arm64(image, wrapper, 0x100)?;
    let getter = insns
        .iter()
        .position(|&(pc, ins)| matches!(ins, Ins::Bl(target) if unwrap_arm64_call(image, pc, target) == Some(api)))
        .ok_or("profile getter missing")?;
    let slot = insns[getter..]
        .iter()
        .find_map(|&(_, ins)| match ins {
            Ins::Load {
                rn: 0,
                offset,
                size: 8,
                mode: Addressing::Offset,
                simd: false,
                ..
            } if offset > 0 => Some(offset as usize),
            _ => None,
        })
        .ok_or("profile slot missing")?;
    let call = getter
        + 1
        + insns[getter + 1..]
            .iter()
            .position(|&(_, ins)| matches!(ins, Ins::Br(_) | Ins::Blr(_)))
            .ok_or("profile slot call missing")?;
    // Verify the wrapper sets x8 (sret) and x3..x7 plus calls an outlined helper for x0..x2 (9 args total).
    let mut regs = [false; 9];
    for &(_, ins) in &insns[getter..call] {
        match ins {
            Ins::MovReg { rd, .. } | Ins::Mov { rd, .. } | Ins::Add { rd, .. } if rd <= 8 => {
                regs[usize::from(rd)] = true;
            }
            Ins::Bl(helper) => {
                if let Ok(h) = decode_arm64(image, helper, 0x24) {
                    for &(_, hi) in &h {
                        match hi {
                            Ins::MovReg { rd, .. } | Ins::Mov { rd, .. } | Ins::Add { rd, .. } if rd <= 8 => {
                                regs[usize::from(rd)] = true;
                            }
                            Ins::Ret | Ins::B(_) => break,
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let count = regs.iter().filter(|&&set| set).count();
    if count != 9 {
        return Err(format!("profile slot takes {count} arguments, expected 9"));
    }
    Ok((wrapper, slot))
}

// Discord sets a tooltip on the devtools "Already subscribed" button with
// tooltip_text then tooltip; their stores give the field offsets.
fn prepare_tooltip(image: &Image) -> Result<(usize, usize), String> {
    if image.arm64 {
        let site = anchor(image, b"DESKTOP_DEVTOOLS_PAYMENT_FLOW_ALREADY_SUBSCRIBED")?;
        let calls = direct_calls(image, site, 0x70, false)?;
        let [_, text_fn, position_fn, ..] = calls.as_slice() else {
            return Err("tooltip setters missing".to_owned());
        };
        let text = decode_arm64(image, *text_fn, 0x40)?
            .into_iter()
            .find_map(|(_, ins)| match ins {
                Ins::Add {
                    rn: 0,
                    imm,
                    flags: false,
                    ..
                } if imm > 0 => Some(imm as usize),
                _ => None,
            });
        let position = decode_arm64(image, *position_fn, 0x60)?
            .into_iter()
            .find_map(|(_, ins)| match ins {
                Ins::Store {
                    rt: 31,
                    rn,
                    offset,
                    size: 1,
                    mode: Addressing::Offset,
                    simd: false,
                } if rn < 29 && offset > 0 => Some(offset as usize),
                _ => None,
            });
        return match (text, position) {
            (Some(text), Some(position)) => Ok((text, position)),
            _ => Err("tooltip fields missing".to_owned()),
        };
    }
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
        (Some(text), Some(position)) => Ok((text, position)),
        _ => Err("tooltip fields missing".to_owned()),
    }
}

fn input_field_anchors(image: &Image) -> Result<(usize, usize, usize), String> {
    if let Ok(picker) = anchor(image, b"8080") {
        // The platform picker creates a FieldState, sets its value and drops its weak handle.
        let start = image.function_start(picker).ok_or("platform picker missing")?;
        let state_new = *direct_calls(image, start, picker - start, false)?
            .last()
            .ok_or("FieldState::new missing")?;
        let [field_value, drop, ..] = direct_calls(image, picker, 0x40, false)?[..] else {
            return Err("FieldState value setter missing".to_owned());
        };
        return Ok((state_new, field_value, drop));
    }

    // The app ID field sets its placeholder before dropping the same weak handle.
    let app_id = anchor(image, b"The build's app id")?;
    let [placeholder, drop, ..] = direct_calls(image, app_id, 0x40, false)?[..] else {
        return Err("app ID field setters missing".to_owned());
    };
    // The perk ID field calls the constructor and value setter before setting that placeholder.
    let mut fields: Vec<_> = image
        .find(b"Perk ID")
        .into_iter()
        .flat_map(|literal| image.lea_refs(literal))
        .filter_map(|site| {
            if direct_calls(image, site, 0x28, false).ok()?.first() != Some(&placeholder) {
                return None;
            }
            let start = image.function_start(site)?;
            let calls = direct_calls(image, start, site - start, false).ok()?;
            let [.., state_new, field_value] = calls[..] else {
                return None;
            };
            Some((state_new, field_value))
        })
        .collect();
    fields.sort_unstable();
    fields.dedup();
    match fields.as_slice() {
        &[(state_new, field_value)] => Ok((state_new, field_value, drop)),
        _ => Err(format!(
            "perk ID FieldState calls not unique ({} matches)",
            fields.len()
        )),
    }
}

fn prepare_inputs(image: &Image, lookup: EntityLookup) -> Result<Inputs, String> {
    let (_, args32) = abi(image);
    let (state_new, field_value, drop) = input_field_anchors(image)?;
    // Each crate keeps an identical copy of cx.new(|cx| FieldState::new(window, cx)),
    // the only callers that drop that handle right after FieldState::new.
    let mut copies: Vec<(usize, usize)> = callers(image, state_new)
        .into_iter()
        .filter(|&at| direct_calls(image, at, 0x40, false).is_ok_and(|calls| calls.get(1) == Some(&drop)))
        .filter_map(|at| image.function_bounds(at))
        .collect();
    copies.sort_unstable();
    copies.dedup();
    let field_new = if image.arm64 {
        // On arm64, LLVM Machine Outliner produces slightly different byte sizes per CGU,
        // so filter to standalone `(app, window) -> handle` wrappers (small functions that
        // call state_new near entry and only read x0, x1, x8).
        let mut arm_copies: Vec<usize> = callers(image, state_new)
            .into_iter()
            .filter(|&at| direct_calls(image, at, 0x40, false).is_ok_and(|calls| calls.get(1) == Some(&drop)))
            .filter_map(|at| {
                let (start, end) = image.function_bounds(at)?;
                if end - start > 0x380 || at - start > 0xc0 {
                    return None;
                }
                let head = decode_arm64(image, start, 0x28).ok()?;
                let mut flat = Vec::new();
                for &(_, ins) in &head {
                    if let Ins::Bl(helper) = ins {
                        if let Ok(h) = decode_arm64(image, helper, 0x24) {
                            for &(_, hi) in &h {
                                if matches!(hi, Ins::Ret | Ins::B(_)) {
                                    break;
                                }
                                flat.push(hi);
                            }
                        }
                        break;
                    }
                    flat.push(ins);
                }
                let saves_args = flat.iter().any(|&i| matches!(i, Ins::MovReg { rm: 0, .. }))
                    && flat.iter().any(|&i| matches!(i, Ins::MovReg { rm: 1, .. }))
                    && flat.iter().any(|&i| matches!(i, Ins::MovReg { rm: 8, .. }))
                    && !flat.iter().any(|&i| matches!(i, Ins::MovReg { rm: 2, .. }));
                saves_args.then_some(start)
            })
            .collect();
        arm_copies.sort_unstable();
        arm_copies.dedup();
        *arm_copies
            .last()
            .ok_or_else(|| format!("FieldState constructor not found ({} matches)", arm_copies.len()))?
    } else {
        match copies.as_slice() {
            [.., (start, end)] if copies.iter().all(|copy| copy.1 - copy.0 == end - start) => *start,
            _ => return Err(format!("FieldState constructor not found ({} matches)", copies.len())),
        }
    };
    let (value_at, field_size) = if image.arm64 {
        let setter = decode_arm64(image, field_value, 0x140)?;
        let mut value_at = None;
        let mut field_size = None;
        let mut sret_reg = Some(8u8);
        let mut max_sret_end = 0usize;
        let mut state = vec![0u8];
        for &(_, ins) in &setter {
            match ins {
                Ins::MovReg { rd, rm } => {
                    state.retain(|&r| r != rd);
                    if state.contains(&rm) {
                        state.push(rd);
                    }
                    if rm == 8 && rd < 29 {
                        sret_reg = Some(rd);
                    }
                }
                Ins::Add {
                    rn, imm, flags: false, ..
                }
                | Ins::Load { rn, offset: imm, .. }
                    if value_at.is_none() && state.contains(&rn) && imm > 0 =>
                {
                    value_at = Some(imm as usize)
                }
                Ins::Mov { rd: 2, imm } if field_size.is_none() && imm > 0 && imm < 0x1000 => {
                    field_size = Some(imm as usize);
                }
                Ins::Store {
                    rn,
                    offset,
                    size,
                    mode: Addressing::Offset,
                    ..
                } if sret_reg == Some(rn) && offset >= 0 => {
                    max_sret_end = max_sret_end.max(offset as usize + size as usize);
                }
                Ins::StorePair {
                    rn,
                    offset,
                    size,
                    mode: Addressing::Offset,
                    ..
                } if sret_reg == Some(rn) && offset >= 0 => {
                    max_sret_end = max_sret_end.max(offset as usize + (size as usize) * 2);
                }
                Ins::Bl(helper) => {
                    if let Ok(h) = decode_arm64(image, helper, 0x24) {
                        for &(_, hi) in &h {
                            match hi {
                                Ins::Mov { rd: 2, imm } if field_size.is_none() && imm > 0 && imm < 0x1000 => {
                                    field_size = Some(imm as usize);
                                }
                                Ins::Ret | Ins::B(_) => break,
                                _ => {}
                            }
                        }
                    }
                    state.retain(|&r| r > 18);
                }
                Ins::Ret => break,
                _ => {}
            }
        }
        let field_size = field_size.or_else(|| (max_sret_end > 0).then_some(max_sret_end));
        (
            value_at.ok_or("FieldState value field missing")?,
            field_size.ok_or("FieldState size missing")?,
        )
    } else {
        let setter = code(image, field_value, 0x110)?;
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
            .find(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && [Register::ECX, args32[2]].contains(&ins.op0_register())
                    && ins.op1_kind() == OpKind::Immediate32
            })
            .map(|ins| ins.immediate32() as usize)
            .ok_or("FieldState size missing")?;
        (value_at, field_size)
    };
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
                    code(image, start, 0x20).is_ok_and(|code| {
                        code.iter().any(|ins| {
                            ins.mnemonic() == Mnemonic::Mov
                                && ins.op0_register() == args32[2]
                                && ins.op1_kind() == OpKind::Immediate32
                        })
                    })
                })
                .collect();
            let [into_any] = into_any[..] else {
                return Err(format!("TextInput into_any not unique ({} matches)", into_any.len()));
            };
            let input_child = callers(image, into_any)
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
    let into_any = *direct_calls(image, input_child, 0x40, false)?
        .first()
        .ok_or("TextInput into AnyElement missing")?;
    if image.arm64 {
        return decode_arm64(image, into_any, 0x30)?
            .into_iter()
            .find_map(|(_, ins)| match ins {
                Ins::Mov { rd: 2, imm } if imm > 0 && imm < 0x1000 => Some(imm as usize),
                _ => None,
            })
            .ok_or_else(|| "TextInput size missing".to_owned());
    }
    let (_, args32) = abi(image);
    code(image, into_any, 0x20)?
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == args32[2] && ins.op1_kind() == OpKind::Immediate32
        })
        .map(|ins| ins.immediate32() as usize)
        .ok_or_else(|| "TextInput size missing".to_owned())
}

// Phoenix passes this string to the setter as a field's placeholder.
fn prepare_placeholder(image: &Image, inputs: &Inputs) -> Result<usize, String> {
    let site = anchor(image, b"The build's app id")?;
    let setter = *direct_calls(image, site, 0x40, false)?
        .first()
        .ok_or("FieldState placeholder setter missing")?;
    let moves_state = if image.arm64 {
        let insns = decode_arm64(image, setter, 0x180)?;
        let mut sret_reg = Some(8u8);
        let mut max_sret_end = 0usize;
        let mut copied_via_memcpy = false;
        for &(_, ins) in &insns {
            match ins {
                Ins::MovReg { rd, rm: 8 } if rd < 29 => sret_reg = Some(rd),
                Ins::Mov { rd: 2, imm } if imm as usize == inputs.field_size => {
                    copied_via_memcpy = true;
                    break;
                }
                Ins::Store {
                    rn,
                    offset,
                    size,
                    mode: Addressing::Offset,
                    ..
                } if sret_reg == Some(rn) && offset >= 0 => {
                    max_sret_end = max_sret_end.max(offset as usize + size as usize);
                }
                Ins::StorePair {
                    rn,
                    offset,
                    size,
                    mode: Addressing::Offset,
                    ..
                } if sret_reg == Some(rn) && offset >= 0 => {
                    max_sret_end = max_sret_end.max(offset as usize + (size as usize) * 2);
                }
                Ins::Bl(helper) => {
                    if decode_arm64(image, helper, 0x24).is_ok_and(|h| {
                        h.iter()
                            .take_while(|&&(_, hi)| !matches!(hi, Ins::Ret))
                            .any(|&(_, hi)| matches!(hi, Ins::Mov { rd: 2, imm } if imm as usize == inputs.field_size))
                    }) {
                        copied_via_memcpy = true;
                        break;
                    }
                }
                Ins::Ret => break,
                _ => {}
            }
        }
        copied_via_memcpy || max_sret_end == inputs.field_size
    } else {
        code(image, setter, 0x180)?
            .iter()
            .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
            .any(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && [Register::ECX, abi(image).1[2]].contains(&ins.op0_register())
                    && ins.op1_kind() == OpKind::Immediate32
                    && ins.immediate32() as usize == inputs.field_size
            })
    };
    match setter != inputs.field_value && moves_state {
        true => Ok(setter),
        false => Err("FieldState placeholder setter not found".to_owned()),
    }
}

fn prepare_views(image: &Image, api: usize, into_any: usize) -> Result<Views, String> {
    if image.arm64 {
        return prepare_views_arm64(image, api, into_any);
    }
    let (args, args32) = abi(image);
    let copy_size = |function: usize| {
        code(image, function, 0x200)
            .ok()?
            .iter()
            .find(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && [Register::ECX, args32[2]].contains(&ins.op0_register())
                    && ins.op1_kind() == OpKind::Immediate32
                    && ins.immediate32() < 0x10000
            })
            .map(|ins| ins.immediate32() as usize)
    };

    // Modal into AnyElement first copies the Modal into the element, then names its type.
    let mut converts: Vec<(usize, usize)> = hosted_type(image, "modal::Modal")?
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
        .filter_map(|site| {
            let start = image.function_start(site)?;
            let body = code(image, start, site - start).ok()?;
            let copy = body.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
            body[..copy]
                .iter()
                .find(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.op0_register() == args32[2]
                        && ins.op1_kind() == OpKind::Immediate32
                })
                .map(|ins| (start, ins.immediate32() as usize))
        })
        .collect();
    converts.dedup();
    let [(modal_any, modal_size)] = converts[..] else {
        return Err(format!("Modal into AnyElement not unique ({} matches)", converts.len()));
    };

    let mut bounds: Vec<(usize, usize)> = callers(image, modal_any)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    bounds.sort_unstable();
    bounds.dedup();
    let mut any_callees: Vec<usize> = bounds
        .into_iter()
        .filter_map(|(start, end)| direct_calls(image, start, end - start, false).ok())
        .flatten()
        .collect();
    any_callees.sort_unstable();
    any_callees.dedup();

    let ids: Vec<usize> = image
        .find(b"mana-modal")
        .into_iter()
        .filter(|&at| image.read(at + b"mana-modal".len(), 1) != Some(b"-"))
        .collect();
    let news: Vec<usize> = any_callees
        .iter()
        .copied()
        .filter(|&callee| {
            code(image, callee, 0x300).is_ok_and(|body| {
                let Some(ret) = body.iter().position(|ins| ins.mnemonic() == Mnemonic::Ret) else {
                    return false;
                };
                let body = &body[..ret];
                body.iter().all(|ins| ins.mnemonic() != Mnemonic::Call)
                    && body.iter().any(|ins| {
                        ins.is_ip_rel_memory_operand() && ids.contains(&(ins.ip_rel_memory_address() as usize))
                    })
            })
        })
        .collect();
    let [modal_new] = news[..] else {
        return Err(format!("Modal::new not unique ({} matches)", news.len()));
    };

    let mut new_bounds: Vec<(usize, usize)> = callers(image, modal_new)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    new_bounds.sort_unstable();
    new_bounds.dedup();
    let mut callees: Vec<usize> = new_bounds
        .iter()
        .copied()
        .filter_map(|(start, end)| direct_calls(image, start, end - start, false).ok())
        .flatten()
        .chain(any_callees)
        .collect();
    callees.sort_unstable();
    callees.dedup();

    // The on_close setter stores the Rc and its vtable as a pair; the vtable's
    // call jumps to code that reads the close slot from the app API table.
    let on_close_pair = |setter: usize| {
        let mut lea = (Register::None, 0);
        let mut stores = Vec::new();
        for ins in code(image, setter, 0x200).ok()? {
            if ins.mnemonic() == Mnemonic::Lea && ins.memory_base() == Register::RIP {
                lea = (ins.op0_register(), ins.memory_displacement64() as usize);
            } else if ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.op1_kind() == OpKind::Register
                && ins.memory_base() != Register::RSP
                && ins.memory_base() != Register::RBP
            {
                let vtable = if ins.op1_register() == lea.0 { lea.1 } else { 0 };
                stores.push((ins.memory_displacement64() as usize, vtable));
            }
        }
        let (field, vtable) = stores.windows(2).find_map(|pair| {
            let [(field, _), (next, vtable)] = *pair else {
                return None;
            };
            (Some(next) == field.checked_add(8) && vtable != 0).then_some((field, vtable))
        })?;
        let call = usize::from_le_bytes(image.read(vtable + 0x20, 8)?.try_into().ok()?);
        let shim = code(image, call, 3).ok()?;
        let mov = shim.first()?;
        (mov.mnemonic() == Mnemonic::Mov && mov.op0_register() == args[1] && mov.op1_register() == args[2])
            .then_some((field, vtable))
    };
    let code_section = image.code().ok_or("code section missing")?;
    let close_from_vtable = |vtable: usize| -> Option<usize> {
        let call = usize::from_le_bytes(image.read(vtable + 0x20, 8)?.try_into().ok()?);
        if !(code_section.base..code_section.base + code_section.size).contains(&call) {
            return None;
        }
        let close_fn = match code(image, call, 9).ok()?.as_slice() {
            [mov, jump, ..]
                if mov.mnemonic() == Mnemonic::Mov
                    && mov.op0_register() == args[1]
                    && mov.op1_register() == args[2]
                    && jump.mnemonic() == Mnemonic::Jmp =>
            {
                if jump.is_ip_rel_memory_operand() {
                    image
                        .read(jump.ip_rel_memory_address() as usize, 8)
                        .and_then(|slot| slot.try_into().ok())
                        .map(usize::from_le_bytes)?
                } else {
                    jump.near_branch_target() as usize
                }
            }
            _ => return None,
        };
        let body = code(image, close_fn, 0x200).ok()?;
        let getter = body.iter().position(|ins| {
            direct_calls(image, ins.ip() as usize, ins.len(), false).is_ok_and(|calls| calls == [api])
        })?;
        body[getter..]
            .iter()
            .find(|ins| {
                (matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp)
                    || ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::RAX)
                    && ins.memory_base() == Register::RAX
            })
            .map(|ins| ins.memory_displacement64() as usize)
    };
    let mut fields = Vec::new();
    let mut closes = Vec::new();
    for &setter in &callees {
        if copy_size(setter) != Some(modal_size) {
            continue;
        }
        if let Some((field, vtable)) = on_close_pair(setter) {
            fields.push(field);
            if let Some(slot) = close_from_vtable(vtable) {
                closes.push(slot);
            }
        }
    }
    if closes.is_empty() {
        let mut api_callers: Vec<usize> = callers(image, api)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        api_callers.sort_unstable();
        api_callers.dedup();
        // The close helper upgrades the Workspace lease, then calls the slot with only the lease and cx.
        for &helper in &api_callers {
            let Ok(body) = code(image, helper, 0x140) else {
                continue;
            };
            let Some(getter) = body.iter().position(|ins| {
                direct_calls(image, ins.ip() as usize, ins.len(), false).is_ok_and(|calls| calls == [api])
            }) else {
                continue;
            };
            let after = &body[getter + 1..];
            let Some(load) = after.iter().position(|ins| {
                (matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp)
                    || (ins.mnemonic() == Mnemonic::Mov
                        && ins.op0_kind() == OpKind::Register
                        && ins.op1_kind() == OpKind::Memory))
                    && ins.memory_base() == Register::RAX
                    && ins.memory_displacement64() >= 0x100
            }) else {
                continue;
            };
            let calls_before: Vec<usize> = body[..getter]
                .iter()
                .filter_map(|ins| call_target(image, ins))
                .collect();
            if !calls_before.iter().any(|&inner| api_callers.contains(&inner)) {
                continue;
            }
            let tests_rax = after
                .iter()
                .take(24)
                .any(|ins| ins.mnemonic() == Mnemonic::Test && ins.op0_register() == Register::RAX);
            let tests_tag = after.iter().take(24).any(|ins| {
                (ins.mnemonic() == Mnemonic::Test
                    && ins.op0_kind() == OpKind::Register
                    && ins.op0_register() != Register::RAX
                    && ins.op0_register().size() == 4)
                    || (ins.mnemonic() == Mnemonic::Cmp
                        && ins.op0_register() != Register::RAX
                        && ins.immediate32to64() == 0)
            });
            let Some(call) = after[load..]
                .iter()
                .position(|ins| matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp))
                .map(|at| load + at)
            else {
                continue;
            };
            let checked = after[..load]
                .iter()
                .rposition(|ins| ins.is_jcc_short_or_near())
                .map_or(0, |at| at + 1);
            let writes = |register: Register| {
                after[checked..call]
                    .iter()
                    .any(|ins| ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == register)
            };
            let two_arguments = after[call].op0_kind() != OpKind::NearBranch64
                && writes(args[1])
                && !writes(args[2])
                && !writes(args[3]);
            if tests_rax && tests_tag && two_arguments {
                closes.push(after[load].memory_displacement64() as usize);
            }
        }
    }
    fields.sort_unstable();
    fields.dedup();
    let [on_close] = fields[..] else {
        return Err(format!("Modal on_close field not unique ({} matches)", fields.len()));
    };
    closes.sort_unstable();
    closes.dedup();
    let [close] = closes[..] else {
        return Err(format!("close slot not unique ({} matches)", closes.len()));
    };

    let is_modal_child = |callee: usize| -> Option<usize> {
        if copy_size(callee) != Some(modal_size) {
            return None;
        }
        let body = code(image, callee, 0x100).ok()?;
        let ret = body
            .iter()
            .position(|ins| ins.mnemonic() == Mnemonic::Ret)
            .unwrap_or(body.len());
        let body = &body[..ret];
        let mut call_positions = body
            .iter()
            .enumerate()
            .filter(|(_, ins)| ins.mnemonic() == Mnemonic::Call);
        let (first_at, first_ins) = call_positions.next()?;
        let first = call_target(image, first_ins)?;
        let calls_into_any = first == into_any
            || code(image, first, 6).is_ok_and(|jump| {
                jump.first()
                    .is_some_and(|ins| ins.mnemonic() == Mnemonic::Jmp && branch_target(image, ins) == Some(into_any))
            });
        if !calls_into_any {
            return None;
        }
        let (second_at, _) = call_positions.next()?;
        let between = &body[first_at + 1..second_at];
        let after_first = &body[first_at + 1..];
        // Modal::child either calls Vec<AnyElement>::push(&mut self.children, &mut elem) out of line
        // or inlines the push (growing self.children and scaling the index by 32 via `shl reg, 5`).
        let passes_stack_elem = between.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Lea
                && ins.op0_register() == args[1]
                && matches!(ins.memory_base(), Register::RSP | Register::RBP)
        });
        let inlined_push = after_first.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Shl && ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == 5
        });
        if !passes_stack_elem && !inlined_push {
            return None;
        }
        between
            .iter()
            .find(|ins| {
                ins.mnemonic() == Mnemonic::Lea
                    && ins.op0_register() == args[0]
                    && !matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP)
            })
            .map(|ins| ins.memory_displacement64() as usize)
    };
    let mut children: Vec<(usize, usize)> = callees
        .iter()
        .copied()
        .filter_map(|callee| is_modal_child(callee).map(|off| (callee, off)))
        .collect();
    children.sort_unstable();
    children.dedup();
    let min_off = children
        .iter()
        .map(|&(_, off)| off)
        .min()
        .ok_or("Modal child missing")?;
    let modal_child = children
        .iter()
        .copied()
        .filter(|&(_, off)| off == min_off)
        .map(|(f, _)| f)
        .max()
        .ok_or("Modal child missing")?;

    // Every view modal wrapper loads the open slot right before the type name.
    let mut opens: Vec<usize> = image
        .find(b"discord_desktop_user_settings::nav::dm_settings_upsell::DmSettingsUpsellDialog")
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
        .filter_map(|site| {
            let start = image.function_start(site)?;
            code(image, start, site - start)
                .ok()?
                .windows(3)
                .rfind(|w| {
                    w[0].mnemonic() == Mnemonic::Test
                        && w[0].op0_register() == Register::RAX
                        && w[1].mnemonic() == Mnemonic::Je
                        && w[2].mnemonic() == Mnemonic::Mov
                        && w[2].op0_kind() == OpKind::Register
                        && w[2].memory_base() == Register::RAX
                })
                .map(|w| w[2].memory_displacement64() as usize)
        })
        .collect();
    opens.sort_unstable();
    opens.dedup();
    let [open] = opens[..] else {
        return Err(format!("view slot not unique ({} matches)", opens.len()));
    };
    // Server Settings upgrades its weak Workspace handle before anything else.
    let settings = image
        .function_start(anchor(image, b"Server Settings opened from a live app workspace")?)
        .ok_or("Server Settings opener missing")?;
    let upgrade = *direct_calls(image, settings, 0x100, false)?
        .first()
        .ok_or("upgrade missing")?;

    let size_offset = locate_modal_size_offset(image, modal_size);
    let views = Views {
        open,
        close,
        upgrade,
        unlock_shared_slow: None,
        modal_new,
        modal_child,
        modal_any,
        modal_size,
        on_close,
        size_offset,
    };
    if views.modal_size > size_of::<ModalBuffer>()
        || views.on_close + 0x10 > views.modal_size
        || views.size_offset.is_some_and(|off| off >= views.modal_size)
        || open > 0x4000
        || close > 0x4000
    {
        return Err("view modal layout changed".to_owned());
    }
    Ok(views)
}

fn prepare_views_arm64(image: &Image, api: usize, into_any: usize) -> Result<Views, String> {
    let copy_size = |function: usize| -> Option<usize> {
        let insns = decode_arm64(image, function, 0x200).ok()?;
        let find_w2 = |code: &[(usize, Ins)]| -> Option<usize> {
            code.iter().find_map(|&(_, ins)| match ins {
                Ins::Mov { rd: 2, imm } if imm > 0 && imm < 0x10000 => Some(imm as usize),
                _ => None,
            })
        };
        for &(_, ins) in &insns {
            match ins {
                Ins::Mov { rd: 2, imm } if imm > 0 && imm < 0x10000 => return Some(imm as usize),
                Ins::Bl(helper) | Ins::B(helper) => {
                    if let Ok(h) = decode_arm64(image, helper, 0x24) {
                        let body: Vec<_> = h
                            .into_iter()
                            .take_while(|&(_, hi)| !matches!(hi, Ins::Ret | Ins::B(_)))
                            .collect();
                        if let Some(sz) = find_w2(&body) {
                            return Some(sz);
                        }
                    }
                }
                Ins::Ret => break,
                _ => {}
            }
        }
        None
    };

    // Modal into AnyElement first copies the Modal into the element, then names its type.
    let mut converts: Vec<(usize, usize)> = hosted_type(image, "modal::Modal")?
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
        .filter_map(|site| {
            let start = image.function_start(site)?;
            let body = decode_arm64(image, start, site - start).ok()?;
            if body
                .iter()
                .any(|&(_, ins)| matches!(ins, Ins::BCond { .. } | Ins::Cbz { .. } | Ins::Tbz { .. }))
            {
                return None;
            }
            let size = body.iter().find_map(|&(_, ins)| match ins {
                Ins::Mov { rd: 2, imm } if imm > 0 && imm < 0x10000 => Some(imm as usize),
                Ins::Bl(helper) => decode_arm64(image, helper, 0x24).ok().and_then(|h| {
                    h.into_iter()
                        .take_while(|&(_, hi)| !matches!(hi, Ins::Ret | Ins::B(_)))
                        .find_map(|(_, hi)| match hi {
                            Ins::Mov { rd: 2, imm } if imm > 0 && imm < 0x10000 => Some(imm as usize),
                            _ => None,
                        })
                }),
                _ => None,
            })?;
            Some((start, size))
        })
        .collect();
    converts.sort_unstable();
    converts.dedup();
    let [(modal_any, modal_size)] = converts[..] else {
        return Err(format!("Modal into AnyElement not unique ({} matches)", converts.len()));
    };

    let mut bounds: Vec<(usize, usize)> = callers(image, modal_any)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    bounds.sort_unstable();
    bounds.dedup();
    let mut any_callees: Vec<usize> = bounds
        .into_iter()
        .filter_map(|(start, end)| direct_calls(image, start, end - start, false).ok())
        .flatten()
        .collect();
    any_callees.sort_unstable();
    any_callees.dedup();

    // Modal::new(&SharedString) is the unique leaf constructor referencing `"mana-modal"` (not `"mana-modal-*"`).
    let ids: Vec<usize> = image
        .find(b"mana-modal")
        .into_iter()
        .filter(|&at| image.read(at + b"mana-modal".len(), 1) != Some(b"-"))
        .collect();
    let mut news: Vec<usize> = any_callees
        .iter()
        .copied()
        .filter(|&callee| {
            decode_arm64(image, callee, 0x300).is_ok_and(|body| {
                let Some(ret) = body.iter().position(|&(_, ins)| matches!(ins, Ins::Ret)) else {
                    return false;
                };
                let body = &body[..ret];
                if body.iter().any(|&(_, ins)| matches!(ins, Ins::Bl(_))) {
                    return false;
                }
                body.windows(2).any(|w| {
                    matches!(
                        (w[0].1, w[1].1),
                        (
                            Ins::Adrp { rd, page },
                            Ins::Add {
                                rn,
                                imm,
                                flags: false,
                                ..
                            }
                        ) if rn == rd && imm >= 0 && ids.contains(&page.wrapping_add(imm as usize))
                    )
                })
            })
        })
        .collect();
    news.sort_unstable();
    news.dedup();
    let [modal_new] = news[..] else {
        return Err(format!("Modal::new not unique ({} matches)", news.len()));
    };

    let mut new_bounds: Vec<(usize, usize)> = callers(image, modal_new)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    new_bounds.sort_unstable();
    new_bounds.dedup();
    let mut callees: Vec<usize> = new_bounds
        .iter()
        .copied()
        .filter_map(|(start, end)| direct_calls(image, start, end - start, false).ok())
        .flatten()
        .chain(any_callees)
        .collect();
    callees.sort_unstable();
    callees.dedup();

    // The on_close setter stores the Rc and its vtable as a pair; the vtable's
    // call jumps to code that reads the close slot from the app API table.
    let code_section = image.code().ok_or("code section missing")?;
    let on_close_pair = |setter: usize| -> Option<(usize, usize)> {
        let setter_insns = decode_arm64(image, setter, 0x180).ok()?;
        let mut lea: Option<(u8, usize)> = None;
        let mut stores: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < setter_insns.len() {
            let (_, ins) = setter_insns[i];
            match ins {
                Ins::Adrp { rd, page } => {
                    if let Some(&(
                        _,
                        Ins::Add {
                            rd: rd2,
                            rn,
                            imm,
                            flags: false,
                        },
                    )) = setter_insns.get(i + 1)
                        && rn == rd
                        && imm >= 0
                    {
                        lea = Some((rd2, page.wrapping_add(imm as usize)));
                        i += 2;
                        continue;
                    }
                }
                Ins::Store {
                    rt,
                    rn,
                    offset,
                    size: 8,
                    mode: Addressing::Offset,
                    simd: false,
                } if rn < 29 && offset > 0 => {
                    let vtable = lea.filter(|&(r, _)| r == rt).map_or(0, |(_, addr)| addr);
                    stores.push((offset as usize, vtable));
                }
                Ins::Bl(helper) => {
                    if let Ok(h) = decode_arm64(image, helper, 0x24) {
                        for &(_, hi) in &h {
                            match hi {
                                Ins::Store {
                                    rt,
                                    rn,
                                    offset,
                                    size: 8,
                                    mode: Addressing::Offset,
                                    simd: false,
                                } if rn < 29 && offset > 0 => {
                                    let vtable = lea.filter(|&(r, _)| r == rt).map_or(0, |(_, addr)| addr);
                                    stores.push((offset as usize, vtable));
                                }
                                Ins::Ret | Ins::B(_) => break,
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let (field, vtable) = stores.iter().find_map(|&(at, _)| {
            stores
                .iter()
                .find(|&&(next, vtable)| Some(next) == at.checked_add(8) && vtable != 0)
                .map(|&(_, vtable)| (at, vtable))
        })?;
        let call = usize::from_le_bytes(image.read(vtable + 0x20, 8)?.try_into().ok()?);
        if !(code_section.base..code_section.base + code_section.size).contains(&call) {
            return None;
        }
        let shim = decode_arm64(image, call, 8).ok()?;
        matches!(shim.as_slice(), [(_, Ins::MovReg { rd: 1, rm: 2 }), (_, Ins::B(_))]).then_some((field, vtable))
    };
    let close_from_vtable = |vtable: usize| -> Option<usize> {
        let call = usize::from_le_bytes(image.read(vtable + 0x20, 8)?.try_into().ok()?);
        if !(code_section.base..code_section.base + code_section.size).contains(&call) {
            return None;
        }
        let close_fn = match decode_arm64(image, call, 8).ok()?.as_slice() {
            [(_, Ins::MovReg { rd: 1, rm: 2 }), (_, Ins::B(target))] => *target,
            _ => return None,
        };
        let close_code = decode_arm64(image, close_fn, 0x200).ok()?;
        let getter = close_code.iter().position(
            |&(pc, ins)| matches!(ins, Ins::Bl(target) if unwrap_arm64_call(image, pc, target) == Some(api)),
        )?;
        close_code[getter..].iter().find_map(|&(_, ins)| match ins {
            Ins::Load {
                rn: 0,
                offset,
                size: 8,
                mode: Addressing::Offset,
                simd: false,
                ..
            } if offset > 0 => Some(offset as usize),
            _ => None,
        })
    };

    let mut fields = Vec::new();
    let mut closes = Vec::new();
    for &setter in &callees {
        if copy_size(setter) != Some(modal_size) {
            continue;
        }
        if let Some((field, vtable)) = on_close_pair(setter) {
            fields.push(field);
            if let Some(slot) = close_from_vtable(vtable) {
                closes.push(slot);
            }
        }
    }
    if closes.is_empty() {
        let mut api_callers: Vec<usize> = callers(image, api)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        api_callers.sort_unstable();
        api_callers.dedup();
        // The close helper upgrades the Workspace lease, then calls the slot with only the lease and cx.
        for &helper in &api_callers {
            let Ok(body) = decode_arm64(image, helper, 0x140) else {
                continue;
            };
            let Some(getter) = body.iter().position(
                |&(pc, ins)| matches!(ins, Ins::Bl(target) if unwrap_arm64_call(image, pc, target) == Some(api)),
            ) else {
                continue;
            };
            let after = &body[getter + 1..];
            let Some((load, slot, register)) =
                after.iter().take(16).enumerate().find_map(|(at, &(_, ins))| match ins {
                    Ins::Load {
                        rt,
                        rn: 0,
                        offset,
                        size: 8,
                        mode: Addressing::Offset,
                        simd: false,
                    } if offset >= 0x100 => Some((at, offset as usize, rt)),
                    _ => None,
                })
            else {
                continue;
            };
            let calls_before = body[..getter].iter().any(|&(pc, ins)| {
                matches!(ins, Ins::Bl(target) if api_callers.contains(&unwrap_arm64_call(image, pc, target).unwrap_or(target)))
            });
            if !calls_before {
                continue;
            }
            let tests_x0 = after
                .iter()
                .take(16)
                .any(|&(_, ins)| matches!(ins, Ins::Cbz { rt: 0, .. }));
            let tests_tag = after
                .iter()
                .take(16)
                .any(|&(_, ins)| matches!(ins, Ins::Cbz { rt, .. } | Ins::Tbz { rt, .. } if rt != 0));
            let Some(call) = after[load..]
                .iter()
                .position(|&(_, ins)| matches!(ins, Ins::Blr(target) if target == register))
                .map(|at| load + at)
            else {
                continue;
            };
            let checked = after[..load]
                .iter()
                .rposition(|&(_, ins)| matches!(ins, Ins::Cbz { .. } | Ins::Tbz { .. } | Ins::BCond { .. }))
                .map_or(0, |at| at + 1);
            let writes = |register: u8| {
                after[checked..call].iter().any(|&(pc, _)| {
                    image.read(pc, 4).is_some_and(|word| {
                        crate::utils::arm64::writes_gpr(
                            u32::from_le_bytes([word[0], word[1], word[2], word[3]]),
                            register,
                        )
                    })
                })
            };
            let passes_cx = after[checked..call].iter().any(|&(_, ins)| {
                matches!(ins, Ins::MovReg { rd: 1, rm }
                    if body[..getter].iter().any(|&(_, saved)| saved == Ins::MovReg { rd: rm, rm: 1 }))
            });
            if tests_x0 && tests_tag && passes_cx && !writes(2) && !writes(3) {
                closes.push(slot);
            }
        }
    }
    fields.sort_unstable();
    fields.dedup();
    let [on_close] = fields[..] else {
        return Err(format!("Modal on_close field not unique ({} matches)", fields.len()));
    };
    closes.sort_unstable();
    closes.dedup();
    let [close] = closes[..] else {
        return Err(format!("close slot not unique ({} matches)", closes.len()));
    };

    let is_modal_child = |callee: usize| -> Option<usize> {
        if copy_size(callee) != Some(modal_size) {
            return None;
        }
        let body = decode_arm64(image, callee, 0x140).ok()?;
        let ret = body
            .iter()
            .position(|&(_, ins)| matches!(ins, Ins::Ret))
            .unwrap_or(body.len());
        let body = &body[..ret];
        let mut call_positions = body.iter().enumerate().filter_map(|(idx, &(pc, ins))| match ins {
            Ins::Bl(target) => Some((idx, unwrap_arm64_call(image, pc, target).unwrap_or(target))),
            _ => None,
        });
        let (first_at, first) = call_positions.next()?;
        let calls_into_any = first == into_any
            || decode_arm64(image, first, 4)
                .is_ok_and(|jump| matches!(jump.first(), Some(&(_, Ins::B(dest))) if dest == into_any));
        if !calls_into_any {
            return None;
        }
        let (second_at, _) = call_positions.next()?;
        let between = &body[first_at + 1..second_at];
        let after_first = &body[first_at + 1..];
        let passes_stack_elem = between.iter().any(|&(_, ins)| {
            matches!(
                ins,
                Ins::Add {
                    rd: 1,
                    rn: 31,
                    flags: false,
                    ..
                } | Ins::MovReg { rd: 1, rm: 31 }
            )
        });
        let inlined_push = after_first.iter().any(|&(_, ins)| {
            matches!(
                ins,
                Ins::StorePair {
                    size: 16,
                    simd: true,
                    ..
                }
            )
        });
        if !passes_stack_elem && !inlined_push {
            return None;
        }
        between.iter().find_map(|&(_, ins)| match ins {
            Ins::Add {
                rd: 0,
                rn,
                imm,
                flags: false,
            } if rn < 29 && imm > 0 => Some(imm as usize),
            Ins::Load {
                rn: 0,
                offset,
                size: 8,
                mode: Addressing::PreIndex,
                simd: false,
                ..
            } if offset > 0 => Some(offset as usize),
            _ => None,
        })
    };
    let mut children: Vec<(usize, usize)> = callees
        .iter()
        .copied()
        .filter_map(|callee| is_modal_child(callee).map(|off| (callee, off)))
        .collect();
    children.sort_unstable();
    children.dedup();
    let min_off = children
        .iter()
        .map(|&(_, off)| off)
        .min()
        .ok_or("Modal child missing")?;
    let modal_child = children
        .iter()
        .copied()
        .filter(|&(_, off)| off == min_off)
        .map(|(f, _)| f)
        .max()
        .ok_or("Modal child missing")?;

    // Every view modal wrapper loads the open slot right before the type name.
    let find_open_slots = |type_name: &[u8]| -> Vec<usize> {
        let mut opens: Vec<usize> = image
            .find(type_name)
            .into_iter()
            .flat_map(|string| image.lea_refs(string))
            .filter_map(|site| {
                let start = image.function_start(site)?;
                decode_arm64(image, start, site - start)
                    .ok()?
                    .windows(2)
                    .rev()
                    .find_map(|w| {
                        let [
                            (
                                _,
                                Ins::Cbz {
                                    rt: 0, nonzero: false, ..
                                },
                            ),
                            (
                                _,
                                Ins::Load {
                                    rn: 0,
                                    offset,
                                    size: 8,
                                    mode: Addressing::Offset,
                                    simd: false,
                                    ..
                                },
                            ),
                        ] = w
                        else {
                            return None;
                        };
                        (*offset > 0).then_some(*offset as usize)
                    })
            })
            .collect();
        opens.sort_unstable();
        opens.dedup();
        opens
    };
    let mut opens = find_open_slots(b"discord_desktop_user_settings::nav::dm_settings_upsell::DmSettingsUpsellDialog");
    if opens.is_empty() {
        opens = find_open_slots(b"discord_desktop_user_settings::nav::download_apps::DownloadAppsModal");
    }
    let [open] = opens[..] else {
        return Err(format!("view slot not unique ({} matches)", opens.len()));
    };

    let settings = image
        .function_start(anchor(image, b"Server Settings opened from a live app workspace")?)
        .ok_or("Server Settings opener missing")?;
    let upgrade = *direct_calls(image, settings, 0x100, false)?
        .first()
        .ok_or("upgrade missing")?;

    let size_offset = locate_modal_size_offset(image, modal_size);
    let unlock_shared_slow = locate_unlock_shared_slow_arm64(image, upgrade);
    let views = Views {
        open,
        close,
        upgrade,
        unlock_shared_slow,
        modal_new,
        modal_child,
        modal_any,
        modal_size,
        on_close,
        size_offset,
    };
    if views.modal_size > size_of::<ModalBuffer>()
        || views.on_close + 0x10 > views.modal_size
        || views.size_offset.is_some_and(|off| off >= views.modal_size)
        || open > 0x4000
        || close > 0x4000
    {
        return Err("view modal layout changed".to_owned());
    }
    Ok(views)
}

// Decode `parking_lot::RawRwLock::unlock_shared_slow` from Phoenix's `WeakEntity::upgrade`:
// fast release subtracts `ONE_READER` (0x10), masks `!0xd`, compares against `0x12`
// (`ONE_READER | WRITERS_PARKED_BIT`), and branches on equal (`b.eq`) to `bl unlock_shared_slow`.
fn locate_unlock_shared_slow_arm64(image: &Image, upgrade: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(upgrade).unwrap_or((upgrade, upgrade + 0x300));
    let len = end.saturating_sub(start).min(0x400);
    let insns = decode_arm64(image, start, len).ok()?;
    let first_bl = |addr: usize| -> Option<usize> {
        let block = decode_arm64(image, addr, 0x24).ok()?;
        for &(pc, ins) in &block {
            match ins {
                Ins::Bl(dest) => return unwrap_arm64_call(image, pc, dest),
                Ins::Ret | Ins::B(_) | Ins::Br(_) | Ins::BCond { .. } | Ins::Cbz { .. } | Ins::Tbz { .. } => {
                    return None;
                }
                _ => {}
            }
        }
        None
    };
    let mut hits = Vec::new();
    for win in insns.windows(2) {
        let [
            (
                _,
                Ins::Add {
                    rd: 31,
                    imm: -0x12,
                    flags: true,
                    ..
                },
            ),
            (br_pc, Ins::BCond { cond, target }),
        ] = win
        else {
            continue;
        };
        if *cond == 0 {
            if let Some(callee) = first_bl(*target) {
                hits.push(callee);
            }
        } else if *cond == 1
            && let Some(callee) = first_bl(br_pc + 4)
        {
            hits.push(callee);
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [only] => Some(only),
        _ => None,
    }
}

// Modal::render_once (anchored on "mana-modal-action-bar") reads self.size (Option<ModalSize>,
// niche 0xff = None) once near its start and compares it against 0xff before computing layout.
fn locate_modal_size_offset(image: &Image, modal_size: usize) -> Option<usize> {
    let mut funcs: Vec<usize> = image
        .find(b"mana-modal-action-bar")
        .into_iter()
        .flat_map(|addr| image.lea_refs(addr))
        .filter_map(|site| image.function_start(site))
        .collect();
    funcs.sort_unstable();
    funcs.dedup();
    let [render_once] = funcs[..] else {
        return None;
    };
    if image.arm64 {
        let insns = decode_arm64(image, render_once, 0x400).ok()?;
        let self_reg = insns
            .iter()
            .take_while(|&&(_, ins)| !matches!(ins, Ins::Bl(_)))
            .find_map(|&(_, ins)| match ins {
                Ins::MovReg { rd, rm: 0 } if (19..=28).contains(&rd) => Some(rd),
                _ => None,
            })?;
        let mut hits: Vec<usize> = insns
            .iter()
            .enumerate()
            .filter_map(|(at, &(_, ins))| {
                let next = insns[at + 1..]
                    .iter()
                    .find(|(_, next)| !matches!(next, Ins::Store { .. }))?;
                match (ins, next.1) {
                    (
                        Ins::Load {
                            rt,
                            rn,
                            offset,
                            size: 1,
                            mode: Addressing::Offset,
                            simd: false,
                        },
                        Ins::Add {
                            rd: 31,
                            rn: cmp_rn,
                            imm: -255,
                            flags: true,
                        },
                    ) if rn == self_reg && cmp_rn == rt && offset >= 0 && (offset as usize) < modal_size => {
                        Some(offset as usize)
                    }
                    _ => None,
                }
            })
            .collect();
        hits.sort_unstable();
        hits.dedup();
        return match hits[..] {
            [offset] => Some(offset),
            _ => None,
        };
    }
    let (args, _) = abi(image);
    let insns = code(image, render_once, 0x500).ok()?;
    // Windows probes large frames with a call followed by `sub rsp, rax`.
    let prologue: Vec<&Instruction> = insns
        .iter()
        .enumerate()
        .take_while(|&(at, ins)| {
            ins.mnemonic() != Mnemonic::Call
                || insns.get(at + 1).is_some_and(|next| {
                    next.mnemonic() == Mnemonic::Sub
                        && next.op0_register() == Register::RSP
                        && next.op1_register() == Register::RAX
                })
        })
        .map(|(_, ins)| ins)
        .collect();
    let spills: Vec<(Register, u64)> = prologue
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.op1_kind() == OpKind::Register
                && (ins.op1_register() == args[0] || ins.op1_register() == args[1])
                && matches!(ins.memory_base(), Register::RSP | Register::RBP)
                && ins.memory_index() == Register::None
        })
        .map(|ins| (ins.memory_base(), ins.memory_displacement64()))
        .collect();
    let mut self_regs: Vec<Register> = prologue
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Register
                && ins.op1_kind() == OpKind::Register
                && (ins.op1_register() == args[0] || ins.op1_register() == args[1])
        })
        .map(|ins| ins.op0_register())
        .collect();
    self_regs.extend(
        insns
            .iter()
            .filter(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Register
                    && ins.op1_kind() == OpKind::Memory
                    && ins.memory_size() == MemorySize::UInt64
                    && ins.memory_index() == Register::None
                    && spills.contains(&(ins.memory_base(), ins.memory_displacement64()))
            })
            .map(|ins| ins.op0_register()),
    );
    let mut hits: Vec<usize> = Vec::new();
    for (idx, ins) in insns.iter().enumerate() {
        if ins.mnemonic() == Mnemonic::Cmp
            && ins.op0_kind() == OpKind::Memory
            && ins.memory_size() == MemorySize::UInt8
            && self_regs.contains(&ins.memory_base())
            && ins.memory_index() == Register::None
            && ins.immediate8() == 0xff
        {
            let disp = ins.memory_displacement64() as usize;
            if disp < modal_size {
                hits.push(disp);
            }
        } else if (ins.mnemonic() == Mnemonic::Movzx || ins.mnemonic() == Mnemonic::Mov)
            && ins.op0_kind() == OpKind::Register
            && ins.op1_kind() == OpKind::Memory
            && ins.memory_size() == MemorySize::UInt8
            && self_regs.contains(&ins.memory_base())
            && ins.memory_index() == Register::None
            && let Some(next) = insns[idx + 1..].iter().find(|next| next.op0_kind() != OpKind::Memory)
            && next.mnemonic() == Mnemonic::Cmp
            && next.op0_kind() == OpKind::Register
            && next.op0_register().full_register() == ins.op0_register().full_register()
            && (next.immediate32() & 0xff) == 0xff
        {
            let disp = ins.memory_displacement64() as usize;
            if disp < modal_size {
                hits.push(disp);
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [offset] => Some(offset),
        _ => None,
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
    let bytes = image.read(start, len).ok_or("modal code outside image")?;
    Ok(Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect())
}

fn modals(image: &Image, settings_section: usize) -> Result<Modals, String> {
    if image.arm64 {
        return modals_arm64(image, settings_section);
    }
    let (args, args32) = abi(image);
    // The settings section reads its user view entity, clones the view's
    // workspace handle and updates that view through update_entity.
    let (start, end) = image
        .function_bounds(settings_section)
        .ok_or("settings section has no unwind info")?;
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
    let settings = calls
        .iter()
        .find_map(|&(_, target)| {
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
        .ok_or("settings user view field missing")?;
    let (read, workspace) = calls
        .windows(2)
        .find_map(|pair| {
            // Either a thunk that offsets the view and jumps to WeakEntity::clone, or the clone inlined at that offset.
            let body = code(image, pair[1].1, 0x40).ok()?;
            match body.as_slice() {
                [offset, jump, ..] if jump.mnemonic() == Mnemonic::Jmp => Some((pair[0].1, add(offset)?)),
                [id, ..]
                    if id.mnemonic() == Mnemonic::Mov
                        && id.op1_kind() == OpKind::Memory
                        && id.memory_base() == args[1]
                        && id.memory_size() == MemorySize::UInt32
                        && body
                            .iter()
                            .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                            .any(|ins| ins.has_lock_prefix() && ins.mnemonic() == Mnemonic::Inc) =>
                {
                    Some((pair[0].1, id.memory_displacement64() as usize))
                }
                _ => None,
            }
        })
        .ok_or("settings workspace handle missing")?;
    let entity = entity_lookup(image, read, args).map(|lookup| EntityRead {
        read,
        workspace,
        lookup,
    });
    let mut updates: Vec<usize> = calls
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
    // Newer builds update the view outside the section, so take the calls that pass its type name and length.
    if updates.is_empty() {
        let name = b"discord_desktop_app_api::nav::settings::user::view::UserSettings";
        updates = image
            .find(name)
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|site| {
                let code = code(image, site, 0x20).ok()?;
                let [lea, rest @ ..] = code.as_slice() else {
                    return None;
                };
                let call = rest.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
                let length = rest[..call].iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.op0_register() == args32[3]
                        && ins.op1_kind() == OpKind::Immediate32
                        && ins.immediate32() as usize == name.len()
                });
                (lea.op0_register() == args[2] && length).then_some(())?;
                direct_calls(image, rest[call].ip() as usize, rest[call].len(), false)
                    .ok()?
                    .first()
                    .copied()
            })
            .collect();
        // A few go through a wrapper that forwards to it, so keep the callee most of them use.
        let count = |target: &usize| updates.iter().filter(|other| *other == target).count();
        let most = updates.iter().map(count).max().unwrap_or(0);
        let mut common: Vec<usize> = updates.iter().copied().filter(|target| count(target) == most).collect();
        common.dedup();
        updates = common;
    }
    let update = match updates.as_slice() {
        [first, rest @ ..] if rest.iter().all(|other| other == first) => *first,
        _ => return Err("settings update_entity not unique".to_owned()),
    };

    // Reset Voice and Video Settings and other confirm dialogs build a confirm
    // body, then hand it to the app API's confirm modal slot from a wrapper.
    let resets: Vec<usize> = image
        .find(b"RESET_VOICE_AND_VIDEO_SETTINGS")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .chain(
            [
                &b"RESET_VOICE_SETTINGS_BODY"[..],
                b"SWITCH_SUBSYSTEM_BODY",
                b"USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
                b"E2EE_CLEAR_VERIFICATION_CONFIRM_SUBTITLE",
            ]
            .into_iter()
            .flat_map(|body_key| {
                image
                    .find(body_key)
                    .into_iter()
                    .flat_map(|at| image.pointer_refs(at))
                    .filter(|&record| image.read(record + 8, 8) == Some(&body_key.len().to_le_bytes()[..]))
                    .flat_map(|record| image.lea_refs(record))
                    .collect::<Vec<_>>()
            }),
        )
        .collect();
    let walked: Vec<(usize, usize, usize, usize, usize)> = resets
        .into_iter()
        .filter_map(|reset| {
            // The opener that calls the builder and then the wrapper may be inlined into the dialog.
            let calls = direct_calls(image, reset, 0x100, false).ok()?;
            let openers = calls
                .iter()
                .filter_map(|&opener| direct_calls(image, opener, 0x80, false).ok());
            [calls.clone()].into_iter().chain(openers).find_map(|calls| {
                calls.windows(2).find_map(|pair| {
                    let [builder, wrapper] = pair else {
                        return None;
                    };
                    let wrapper_code = code(image, *wrapper, 0x80).ok()?;
                    let at = wrapper_code.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
                    let api = direct_calls(image, wrapper_code[at].ip() as usize, wrapper_code[at].len(), false)
                        .ok()?
                        .pop()?;
                    let rest = &wrapper_code[at + 1..];
                    let confirm = rest
                        .iter()
                        .find(|ins| {
                            ins.mnemonic() == Mnemonic::Mov
                                && ins.op1_kind() == OpKind::Memory
                                && ins.memory_base() == Register::RAX
                        })?
                        .memory_displacement64() as usize;
                    let body = rest
                        .windows(2)
                        .find_map(|pair| match (pair[0].mnemonic(), pair[1].mnemonic()) {
                            (Mnemonic::Push, Mnemonic::Pop) if pair[1].op0_register() == Register::RCX => {
                                Some(pair[0].immediate8to64() as usize)
                            }
                            (Mnemonic::Mov, _)
                                if [Register::ECX, args32[2]].contains(&pair[0].op0_register())
                                    && pair[0].op1_kind() == OpKind::Immediate32 =>
                            {
                                Some(pair[0].immediate32() as usize)
                            }
                            _ => None,
                        })?;
                    Some((*builder, *wrapper, api, confirm, body))
                })
            })
        })
        .collect();
    let [(builder, wrapper, api, confirm, body), ..] = walked[..] else {
        return Err("confirm modal API missing".to_owned());
    };
    if walked.iter().any(|&(other, _, other_api, other_confirm, other_body)| {
        (other, other_api, other_confirm, other_body) != (builder, api, confirm, body)
    }) {
        return Err("confirm dialogs disagree on the confirm modal API".to_owned());
    }
    if body > 0x100 || confirm > 0x4000 {
        return Err("confirm modal API layout changed".to_owned());
    }
    Ok(Modals {
        settings,
        entity,
        update,
        api,
        confirm,
        builder,
        wrapper,
        body,
    })
}

fn modals_arm64(image: &Image, settings_section: usize) -> Result<Modals, String> {
    let (start, end) = image
        .function_bounds(settings_section)
        .ok_or("settings section has no bounds")?;
    let section = decode_arm64(image, start, end - start)?;
    let calls: Vec<(usize, usize)> = section
        .iter()
        .enumerate()
        .filter_map(|(at, &(pc, ins))| match ins {
            Ins::Bl(target) => unwrap_arm64_call(image, pc, target).map(|real| (at, real)),
            _ => None,
        })
        .collect();
    // Settings user view field: function loads a 32-bit field at #off from x0 or its copy, cbz, and adds #off to x0.
    let settings = calls
        .iter()
        .find_map(|&(_, target)| {
            let body = decode_arm64(image, target, 0x60).ok()?;
            let mut zero_tested = Vec::new();
            for pair in body.windows(2) {
                if let [
                    (
                        _,
                        Ins::Load {
                            rt,
                            rn,
                            offset,
                            size: 4,
                            mode: Addressing::Offset,
                            simd: false,
                        },
                    ),
                    (
                        _,
                        Ins::Cbz {
                            rt: crt,
                            nonzero: false,
                            ..
                        },
                    ),
                ] = pair
                    && *rn < 29
                    && *offset > 0
                    && *crt == *rt
                {
                    zero_tested.push(*offset as usize);
                }
            }
            zero_tested.into_iter().find(|&off| {
                body.iter().any(|&(_, ins)| {
                    matches!(
                        ins,
                        Ins::Add {
                            rd,
                            rn: 0,
                            imm,
                            flags: false,
                        } if rd < 29 && imm as usize == off
                    )
                })
            })
        })
        .ok_or("settings user view field missing")?;

    // (read, workspace): pair where second function is `add x0, x0, #off; b clone` or inlined `WeakEntity::clone`.
    let (read, workspace) = calls
        .windows(2)
        .find_map(|pair| {
            let body = decode_arm64(image, pair[1].1, 0x40).ok()?;
            match body.as_slice() {
                [
                    (
                        _,
                        Ins::Add {
                            rd: 0,
                            rn: 0,
                            imm,
                            flags: false,
                        },
                    ),
                    (_, Ins::B(_)),
                    ..,
                ] if *imm > 0 && entity_lookup_arm64(image, pair[0].1).is_ok() => Some((pair[0].1, *imm as usize)),
                [
                    (
                        _,
                        Ins::Load {
                            rn: 0,
                            offset: o0,
                            size: 4,
                            mode: Addressing::Offset,
                            simd: false,
                            ..
                        },
                    ),
                    (
                        _,
                        Ins::Load {
                            rn: 0,
                            offset: o1,
                            size: 4,
                            mode: Addressing::Offset,
                            simd: false,
                            ..
                        },
                    ),
                    (
                        _,
                        Ins::Load {
                            rn: 0,
                            offset: o2,
                            size: 8,
                            mode: Addressing::Offset,
                            simd: false,
                            ..
                        },
                    ),
                    rest @ ..,
                ] if *o0 > 0 && *o1 == *o0 + 4 && *o2 == *o0 + 8 => {
                    let ret = rest
                        .iter()
                        .position(|&(_, ins)| matches!(ins, Ins::Ret))
                        .unwrap_or(rest.len());
                    let head = &rest[..ret];
                    let checks_unallocated = head.iter().any(|&(_, ins)| {
                        matches!(
                            ins,
                            Ins::Add {
                                rd: 31,
                                imm: 1,
                                flags: true,
                                ..
                            }
                        )
                    });
                    let stores_weak = head.iter().any(|&(_, ins)| {
                        matches!(
                            ins,
                            Ins::Store {
                                rn: 8,
                                offset: 8,
                                size: 8,
                                mode: Addressing::Offset,
                                simd: false,
                                ..
                            }
                        )
                    });
                    (checks_unallocated && stores_weak).then_some((pair[0].1, *o0 as usize))
                }
                _ => None,
            }
        })
        .ok_or("settings workspace handle missing")?;

    let entity = entity_lookup_arm64(image, read).map(|lookup| EntityRead {
        read,
        workspace,
        lookup,
    });

    // update_entity: called with x5 set to an adrp+add vtable and w3 set to a small type-name length (<= 128).
    // Newer builds outline the call into a small 1-hop helper called from `section`.
    let scan_updates = |code: &[(usize, Ins)]| -> Vec<usize> {
        code.iter()
            .enumerate()
            .filter_map(|(at, &(pc, ins))| {
                let Ins::Bl(raw_target) = ins else {
                    return None;
                };
                let real = unwrap_arm64_call(image, pc, raw_target)?;
                let pre = &code[at.saturating_sub(10)..at];
                let has_vtable = pre.windows(2).any(|w| {
                    matches!(
                        w,
                        [
                            (_, Ins::Adrp { rd: 5, .. }),
                            (
                                _,
                                Ins::Add {
                                    rd: 5,
                                    rn: 5,
                                    flags: false,
                                    ..
                                }
                            )
                        ]
                    )
                });
                if !has_vtable {
                    return None;
                }
                let has_len = pre
                    .iter()
                    .any(|&(_, pi)| matches!(pi, Ins::Mov { rd: 3, imm } if (16..=128).contains(&imm)))
                    || (raw_target != real
                        && decode_arm64(image, raw_target, 0x24).is_ok_and(|h| {
                            h.iter()
                                .any(|&(_, hi)| matches!(hi, Ins::Mov { rd: 3, imm } if (16..=128).contains(&imm)))
                        }));
                has_len.then_some(real)
            })
            .collect()
    };
    let mut updates = scan_updates(&section);
    if updates.is_empty() {
        let mut seen = std::collections::BTreeSet::new();
        for &(_, target) in &calls {
            if !seen.insert(target) {
                continue;
            }
            let Some((cs, ce)) = image.function_bounds(target) else {
                continue;
            };
            if cs != target || ce <= cs || ce - cs > 0x400 {
                continue;
            }
            if let Ok(helper) = decode_arm64(image, cs, ce - cs) {
                updates.extend(scan_updates(&helper));
            }
        }
    }
    let update = match updates.as_slice() {
        [first, rest @ ..] if rest.iter().all(|other| other == first) => *first,
        _ => return Err("settings update_entity not unique".to_owned()),
    };

    // Reset Voice and Video Settings and other confirm dialogs build a confirm
    // body, then hand it to the app API's confirm modal slot from a wrapper.
    let resets: Vec<usize> = image
        .find(b"RESET_VOICE_AND_VIDEO_SETTINGS")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .chain(
            [
                &b"RESET_VOICE_SETTINGS_BODY"[..],
                b"SWITCH_SUBSYSTEM_BODY",
                b"USER_SETTINGS_VOICE_SYSTEM_PICKER_RESTART_REQUIRED_BODY",
                b"E2EE_CLEAR_VERIFICATION_CONFIRM_SUBTITLE",
            ]
            .into_iter()
            .flat_map(|body_key| {
                image
                    .find(body_key)
                    .into_iter()
                    .flat_map(|at| image.pointer_refs(at))
                    .filter(|&record| image.read(record + 8, 8) == Some(&body_key.len().to_le_bytes()[..]))
                    .flat_map(|record| image.lea_refs(record))
                    .collect::<Vec<_>>()
            }),
        )
        .collect();
    if resets.is_empty() {
        return Err("reset voice settings not found".to_owned());
    }
    let walked: Vec<(usize, usize, usize, usize, usize)> = resets
        .into_iter()
        .filter_map(|reset| {
            let calls = direct_calls(image, reset, 0x100, false).ok()?;
            let openers = calls
                .iter()
                .filter_map(|&opener| direct_calls(image, opener, 0x80, false).ok());
            [calls.clone()].into_iter().chain(openers).find_map(|calls| {
                calls.windows(2).find_map(|pair| {
                    let [builder, wrapper] = pair else {
                        return None;
                    };
                    let wrapper_code = decode_arm64(image, *wrapper, 0x100).ok()?;
                    let (at, api, confirm) = wrapper_code.windows(3).enumerate().find_map(|(i, w)| {
                        let [
                            (pc, Ins::Bl(target)),
                            (
                                _,
                                Ins::Cbz {
                                    rt: 0, nonzero: false, ..
                                },
                            ),
                            (
                                _,
                                Ins::Load {
                                    rn: 0,
                                    offset,
                                    size: 8,
                                    mode: Addressing::Offset,
                                    simd: false,
                                    ..
                                },
                            ),
                        ] = w
                        else {
                            return None;
                        };
                        if *offset <= 0 {
                            return None;
                        }
                        let api = unwrap_arm64_call(image, *pc, *target)?;
                        Some((i + 2, api, *offset as usize))
                    })?;
                    let rest = &wrapper_code[at + 1..];
                    let body = rest
                        .iter()
                        .find_map(|&(_, ins)| match ins {
                            Ins::Mov { rd: 2, imm } if imm > 0 && imm <= 0x100 => Some(imm as usize),
                            Ins::Bl(helper) => decode_arm64(image, helper, 0x24).ok().and_then(|h| {
                                h.into_iter().find_map(|(_, hi)| match hi {
                                    Ins::Mov { rd: 2, imm } if imm > 0 && imm <= 0x100 => Some(imm as usize),
                                    _ => None,
                                })
                            }),
                            _ => None,
                        })
                        .or_else(|| {
                            // Newer Canary builds inline `memcpy(sp, body, size)` into SIMD `stp`/`str` into `[sp, #off]`.
                            let mut saw_zero = false;
                            let mut max_end = 0usize;
                            for &(_, ins) in rest {
                                match ins {
                                    Ins::Blr(_) | Ins::Ret => break,
                                    Ins::StorePair {
                                        rn: 31,
                                        offset,
                                        size,
                                        mode: Addressing::Offset,
                                        simd: true,
                                        ..
                                    } if offset >= 0 => {
                                        if offset == 0 {
                                            saw_zero = true;
                                        }
                                        max_end = max_end.max(offset as usize + size as usize * 2);
                                    }
                                    Ins::Store {
                                        rn: 31,
                                        offset,
                                        size,
                                        mode: Addressing::Offset,
                                        simd: true,
                                        ..
                                    } if offset >= 0 => {
                                        if offset == 0 {
                                            saw_zero = true;
                                        }
                                        max_end = max_end.max(offset as usize + size as usize);
                                    }
                                    _ => {}
                                }
                            }
                            (saw_zero && max_end > 0 && max_end <= 0x100).then_some(max_end)
                        })?;
                    Some((*builder, *wrapper, api, confirm, body))
                })
            })
        })
        .collect();
    let Some(&(builder, wrapper, api, confirm, body)) = walked.first() else {
        return Err("confirm modal API missing".to_owned());
    };
    if !walked.iter().all(|&(_, _, other_api, other_confirm, other_body)| {
        other_api == api && other_confirm == confirm && other_body == body
    }) {
        return Err("confirm modal API not unique".to_owned());
    }
    if body > 0x100 || confirm > 0x4000 {
        return Err("confirm modal API layout changed".to_owned());
    }
    Ok(Modals {
        settings,
        entity,
        update,
        api,
        confirm,
        builder,
        wrapper,
        body,
    })
}

fn entity_lookup_arm64(image: &Image, read: usize) -> Result<EntityLookup, String> {
    let (_, end) = image
        .function_bounds(read)
        .ok_or_else(|| format!("entity read {read:#x} has no function bounds"))?;
    let insns = decode_arm64(image, read, end - read)?;
    let mut saw_id = false;
    let mut entities = None;
    for &(pc, ins) in &insns {
        match ins {
            Ins::LoadPair {
                rn: 0,
                offset: 0,
                size: 4,
                mode: Addressing::Offset,
                simd: false,
                ..
            } => saw_id = true,
            Ins::Load {
                rn: 0,
                offset: 0 | 4,
                size: 4,
                mode: Addressing::Offset,
                simd: false,
                ..
            } => saw_id = true,
            Ins::Add {
                rn: 1,
                imm,
                flags: false,
                ..
            } if imm > 0 && (imm as usize) < ENTITY_MAP_MAX => entities = Some(imm as usize),
            Ins::Bl(target) => {
                // LLVM may outline the entity-id load, entities-map add, and tail branch into one helper
                // (`ldp w8, w2, [x0]; add x0, x1, #entities; mov x1, x8; b lookup`).
                if (!saw_id || entities.is_none())
                    && let Ok(h) = decode_arm64(image, target, 0x24)
                {
                    for &(_, hi) in &h {
                        match hi {
                            Ins::LoadPair {
                                rn: 0,
                                offset: 0,
                                size: 4,
                                mode: Addressing::Offset,
                                simd: false,
                                ..
                            }
                            | Ins::Load {
                                rn: 0,
                                offset: 0 | 4,
                                size: 4,
                                mode: Addressing::Offset,
                                simd: false,
                                ..
                            } => saw_id = true,
                            Ins::Add {
                                rd: 0,
                                rn: 1,
                                imm,
                                flags: false,
                            } if imm > 0 && (imm as usize) < ENTITY_MAP_MAX => {
                                entities = Some(imm as usize);
                            }
                            Ins::B(dest) if saw_id => {
                                let entities = entities
                                    .ok_or_else(|| format!("entity read {read:#x}: entity map offset missing"))?;
                                let function = unwrap_arm64_call(image, pc, dest)
                                    .ok_or_else(|| format!("entity read {read:#x}: lookup call left code"))?;
                                return Ok(EntityLookup { function, entities });
                            }
                            Ins::Ret => break,
                            _ => {}
                        }
                    }
                }
                if !saw_id {
                    return Err(format!("entity read {read:#x}: call before entity id load"));
                }
                let entities = entities.ok_or_else(|| format!("entity read {read:#x}: entity map offset missing"))?;
                let function = unwrap_arm64_call(image, pc, target)
                    .ok_or_else(|| format!("entity read {read:#x}: lookup call left code"))?;
                return Ok(EntityLookup { function, entities });
            }
            _ => {}
        }
    }
    Err(format!("entity read {read:#x}: no lookup call"))
}

fn entity_lookup(image: &Image, read: usize, args: [Register; 4]) -> Result<EntityLookup, String> {
    let (_, end) = image
        .function_bounds(read)
        .ok_or_else(|| format!("entity read {read:#x} has no function bounds"))?;
    let bytes = image.read(read, end - read).ok_or("modal code outside image")?;
    let read_code = Decoder::with_ip(64, bytes, read as u64, DecoderOptions::NONE);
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
                continue;
            }
            (Mnemonic::Mov, OpKind::Memory, OpKind::Register)
                if ins.memory_base() == Register::RSP
                    && ins.memory_index() == Register::None
                    && ins.segment_prefix() == Register::None
                    && ins.op1_register().is_gpr64() =>
            {
                continue;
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
                return Err(
                    "an instruction other than a push, a stack reservation or spill, a register move, an id load or a lea from the app or the stack sits before the call",
                );
            }
        };
        match family(to) {
            Some(index) if Some(index) == family(Register::RSP) => {
                return Err("the stack pointer is written other than by a push or a stack reservation");
            }
            Some(index) if Some(index) == family(args[3]) => {
                return Err("an argument register past the third is written before the call");
            }
            Some(index) => held[index] = value,
            None => {}
        }
    }
    Err("no call before the function ends")
}

fn confirm_body(image: &Image, modals: &Modals) -> Result<Confirm, String> {
    let labels = 4 * size_of::<SharedString>();
    match modals.body {
        body if body == labels + 8 => confirm_labels(image, modals, labels),
        CONFIRM_RECORDS_BODY => confirm_records(image, modals),
        body => Err(format!(
            "confirm body is 0x{body:x} bytes, expected 0x{:x} for SharedString labels or 0x{CONFIRM_RECORDS_BODY:x} for intl records",
            labels + 8
        )),
    }
}

fn confirm_labels(image: &Image, modals: &Modals, labels: usize) -> Result<Confirm, String> {
    if image.arm64 {
        let builder_code = decode_arm64(image, modals.builder, 0x100)?;
        let (at, variant) = builder_code
            .windows(2)
            .enumerate()
            .find_map(|(i, w)| {
                let [
                    (_, Ins::Mov { rd, imm: 2 }),
                    (
                        _,
                        Ins::Store {
                            rt,
                            rn,
                            offset,
                            size: 1,
                            mode: Addressing::Offset,
                            simd: false,
                        },
                    ),
                ] = w
                else {
                    return None;
                };
                (*rt == *rd && *rn < 29 && *offset > 0).then_some((i + 1, *offset as usize))
            })
            .ok_or("confirm body variant missing")?;
        let cancel = builder_code[..at]
            .iter()
            .filter_map(|&(_, ins)| match ins {
                Ins::Store {
                    rn,
                    offset,
                    size: 16,
                    mode: Addressing::Offset,
                    simd: true,
                    ..
                } if rn < 29 && offset >= 0 && (offset as usize) < variant => Some(offset as usize),
                _ => None,
            })
            .max()
            .ok_or("confirm body cancel missing")?;
        if cancel + size_of::<SharedString>() != variant || variant != labels {
            return Err("confirm modal layout changed".to_owned());
        }
        return Ok(Confirm::Labels { cancel, variant });
    }
    let builder_code = code(image, modals.builder, 0x100)?;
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

// ASM: the body is Option<Message> at 0, three Messages, then the variant byte. The wrapper drops a body it cannot open with a tail jump to the body drop, which drops each Message, then tail jumps to the Option drop.
fn confirm_records(image: &Image, modals: &Modals) -> Result<Confirm, String> {
    if image.arm64 {
        return confirm_records_arm64(image, modals);
    }
    let (args, _) = abi(image);
    let variant = CONFIRM_RECORDS_BODY - 8;
    let heap = |ins: &Instruction| {
        ins.op0_kind() == OpKind::Memory
            && ins.memory_index() == Register::None
            && !matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP)
    };
    let builder: Vec<_> = code(image, modals.builder, 0x200)?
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
                .and_then(|load| image.read(load.ip_rel_memory_address() as usize, 8))
                .map(|slot| usize::from_le_bytes(slot.try_into().unwrap())),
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
    let tail = |function: usize, len: usize| -> Result<usize, String> {
        let (start, end) = image.function_bounds(function).unwrap_or((function, function + len));
        code(image, function, (end - function).min(len))?
            .into_iter()
            .filter(|ins| ins.mnemonic() == Mnemonic::Jmp && ins.op0_kind() == OpKind::NearBranch64)
            .map(|ins| ins.near_branch_target() as usize)
            .rfind(|target| !(start..end).contains(target))
            .ok_or_else(|| format!("no tail jump in {function:#x}"))
    };
    let body_drop = tail(modals.wrapper, 0x200)?;
    let (_, drop_end) = image
        .function_bounds(body_drop)
        .filter(|&(start, _)| start == body_drop)
        .ok_or("confirm body drop has no unwind info")?;
    let cancel_drop = tail(body_drop, 0x80)?;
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
    let (option, payload_offset) = if cancel_drop == message_drop {
        // Newer builds inline Option::drop into body_drop and tail-jump straight to message_drop.
        let inline = drop_code
            .windows(4)
            .rposition(|w| {
                w[0].mnemonic() == Mnemonic::Cmp
                    && w[0].memory_displacement64() == 0
                    && matches!(w[0].memory_size(), MemorySize::UInt8 | MemorySize::UInt64)
                    && w[0].immediate32to64() == 0
                    && w[1].mnemonic() == Mnemonic::Je
            })
            .and_then(|test| {
                drop_code[test..]
                    .iter()
                    .find(|ins| {
                        ins.mnemonic() == Mnemonic::Add
                            && ins.op0_register() != Register::RSP
                            && ins.op1_kind() == OpKind::Immediate8to64
                    })
                    .map(|ins| ins.immediate32to64() as usize)
            })
            .ok_or_else(|| format!("{cancel_drop:#x} is not an inlined cancel Option drop"))?;
        (inline, inline)
    } else {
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
        (option, 0)
    };
    let message = fields.first().map_or(0, |first| first - option);
    if option != 8
        || fields != [option + message, option + 2 * message, option + 3 * message]
        || option + 4 * message != variant
    {
        return Err(format!(
            "confirm body fields {fields:x?} with the cancel at 0x{option:x} do not fit 0x{CONFIRM_RECORDS_BODY:x} bytes"
        ));
    }
    Ok(Confirm::Records {
        cancel_drop,
        payload_offset,
    })
}

fn confirm_records_arm64(image: &Image, modals: &Modals) -> Result<Confirm, String> {
    let variant = CONFIRM_RECORDS_BODY - 8;
    let builder = decode_arm64(image, modals.builder, 0x200)?;
    let end = builder
        .iter()
        .position(|&(_, ins)| matches!(ins, Ins::Ret | Ins::B(_)))
        .unwrap_or(builder.len());
    let body = &builder[..end];
    // Confirm builder writes Option::Some discriminant `1` at [out + 0] (inline or via an outlined helper)
    // and variant byte `2` at [out + variant].
    let sets_some = |insns: &[(usize, Ins)]| {
        insns.windows(2).any(|w| {
            matches!(
                w,
                [(_, Ins::Mov { rd, imm: 1 }), (_, Ins::Store {
                    rt,
                    rn,
                    offset: 0,
                    size: 8,
                    mode: Addressing::Offset,
                    simd: false,
                })] if *rt == *rd && *rn < 29
            )
        })
    };
    let some = sets_some(body)
        || body.iter().any(|&(_, ins)| {
            let Ins::Bl(helper) = ins else { return false };
            decode_arm64(image, helper, 24).is_ok_and(|h| {
                let h_end = h.iter().position(|&(_, hi)| matches!(hi, Ins::Ret)).unwrap_or(0);
                sets_some(&h[..h_end])
            })
        });
    let style = body.windows(2).any(|w| {
        matches!(
            w,
            [(_, Ins::Mov { rd, imm: 2 }), (_, Ins::Store {
                rt,
                rn,
                offset,
                size: 1,
                mode: Addressing::Offset,
                simd: false,
            })] if *rt == *rd && *rn < 29 && *offset as usize == variant
        )
    });
    if !some || !style {
        return Err("confirm builder does not set a cancel and the variant".to_owned());
    }
    let mut makers: Vec<usize> = body
        .iter()
        .filter_map(|&(pc, ins)| match ins {
            Ins::Bl(target) => unwrap_arm64_call(image, pc, target),
            _ => None,
        })
        .collect();
    let calls = makers.len();
    makers.dedup();
    let [maker] = makers[..] else {
        return Err(format!(
            "confirm builder calls {calls} functions, expected one Message maker four times"
        ));
    };
    let reads_hash = decode_arm64(image, maker, 0x80)?.iter().any(|&(_, ins)| {
        matches!(
            ins,
            Ins::Load {
                rn,
                offset,
                size: 8,
                mode: Addressing::Offset,
                simd: false,
                ..
            } if rn < 29 && offset as usize == size_of::<IntlRecord>() - 8
        )
    });
    if calls != 4 || !reads_hash {
        return Err("confirm Message maker does not take an intl record".to_owned());
    }
    let tail_arm64 = |function: usize, len: usize| -> Result<usize, String> {
        let (start, end) = image.function_bounds(function).unwrap_or((function, function + len));
        let insns = decode_arm64(image, function, (end - function).min(len))?;
        let target = insns
            .iter()
            .rev()
            .find_map(|&(pc, ins)| match ins {
                Ins::B(dest) if !(start..end).contains(&dest) => Some((pc, dest)),
                _ => None,
            })
            .ok_or_else(|| format!("no tail jump in {function:#x}"))?;
        // Unwrap any outlined epilogue stub (restores callee-saved regs / releases sp, no `bl`,
        // tail-branches to the real drop) even if it has its own `LC_FUNCTION_STARTS` entry.
        let mut dest = target.1;
        for _ in 0..3 {
            let Ok(h) = decode_arm64(image, dest, 32) else { break };
            let mut tail = None;
            let mut epilogue_only = true;
            for &(_, hi) in &h {
                match hi {
                    Ins::B(next) => {
                        tail = Some(next);
                        break;
                    }
                    Ins::Load { rn: 31, .. }
                    | Ins::LoadPair { rn: 31, .. }
                    | Ins::Add {
                        rd: 31,
                        rn: 31,
                        flags: false,
                        ..
                    } => {}
                    _ => {
                        epilogue_only = false;
                        break;
                    }
                }
            }
            match tail.filter(|_| epilogue_only) {
                Some(next) => dest = next,
                None => break,
            }
        }
        Ok(dest)
    };
    let body_drop = tail_arm64(modals.wrapper, 0x200)?;
    let (_, drop_end) = image
        .function_bounds(body_drop)
        .filter(|&(start, _)| start == body_drop)
        .ok_or("confirm body drop has no unwind info")?;
    let cancel_drop = tail_arm64(body_drop, drop_end - body_drop)?;
    let drop_code: Vec<_> = decode_arm64(image, body_drop, drop_end - body_drop)?
        .into_iter()
        .take_while(|&(_, ins)| !matches!(ins, Ins::B(t) if t == cancel_drop))
        .collect();
    let mut fields = Vec::new();
    let mut message_drop = None;
    for pair in drop_code.windows(2) {
        let [(_, set), (call_pc, Ins::Bl(target))] = pair else {
            continue;
        };
        let Some(real) = unwrap_arm64_call(image, *call_pc, *target) else {
            continue;
        };
        let Ins::Add {
            rd: 0,
            rn,
            imm,
            flags: false,
        } = *set
        else {
            return Err(format!("confirm body drop at {call_pc:#x} has an unknown call"));
        };
        if rn >= 29 || imm <= 0 {
            return Err(format!("confirm body drop at {call_pc:#x} has an unknown offset"));
        }
        if *message_drop.get_or_insert(real) != real {
            return Err("confirm body drop calls two drops".to_owned());
        }
        fields.push(imm as usize);
    }
    let message_drop = message_drop.ok_or("confirm body drop calls nothing")?;
    let (option, payload_offset) = if cancel_drop == message_drop {
        // Newer builds inline Option::drop into body_drop and tail-jump straight to message_drop:
        // `ldr xR, [base, #0]; cbz xR, ...; add x0, base, #option; ...; b message_drop`.
        let inline = drop_code
            .windows(3)
            .rfind(|w| {
                matches!(
                    (w[0].1, w[1].1, w[2].1),
                    (
                        Ins::Load {
                            rt,
                            rn,
                            offset: 0,
                            size: 8,
                            mode: Addressing::Offset,
                            simd: false,
                        },
                        Ins::Cbz {
                            rt: crt,
                            nonzero: false,
                            ..
                        },
                        Ins::Add {
                            rd: 0,
                            rn: arn,
                            imm,
                            flags: false,
                        },
                    ) if rt == crt && rn < 29 && arn == rn && imm > 0
                )
            })
            .and_then(|w| match w[2].1 {
                Ins::Add { imm, .. } => Some(imm as usize),
                _ => None,
            })
            .ok_or_else(|| format!("{cancel_drop:#x} is not an inlined cancel Option drop"))?;
        (inline, inline)
    } else {
        let cancel_insns = decode_arm64(image, cancel_drop, 0x14)?;
        let option = match cancel_insns.as_slice() {
            [
                (
                    _,
                    Ins::Load {
                        rt,
                        rn: 0,
                        offset,
                        size: 8,
                        mode: Addressing::PostIndex,
                        simd: false,
                    },
                ),
                (
                    _,
                    Ins::Cbz {
                        rt: crt,
                        nonzero: false,
                        ..
                    },
                ),
                (_, Ins::B(dest)),
                ..,
            ] if *rt == *crt && *offset > 0 && *dest == message_drop => *offset as usize,
            [
                (
                    _,
                    Ins::Load {
                        rt,
                        rn: 0,
                        offset: 0,
                        size: 8,
                        mode: Addressing::Offset,
                        simd: false,
                    },
                ),
                (
                    _,
                    Ins::Cbz {
                        rt: crt,
                        nonzero: false,
                        ..
                    },
                ),
                (
                    _,
                    Ins::Add {
                        rd: 0,
                        rn: 0,
                        imm,
                        flags: false,
                    },
                ),
                (_, Ins::B(dest)),
                ..,
            ] if *rt == *crt && *imm > 0 && *dest == message_drop => *imm as usize,
            _ => return Err(format!("{cancel_drop:#x} is not the cancel Option drop")),
        };
        (option, 0)
    };
    let message = fields.first().map_or(0, |first| first - option);
    if option != 8
        || fields != [option + message, option + 2 * message, option + 3 * message]
        || option + 4 * message != variant
    {
        return Err(format!(
            "confirm body fields {fields:x?} with the cancel at 0x{option:x} do not fit 0x{CONFIRM_RECORDS_BODY:x} bytes"
        ));
    }
    Ok(Confirm::Records {
        cancel_drop,
        payload_offset,
    })
}

fn prepare_text_inputs(image: &Image, lookup: EntityLookup) -> Result<(), String> {
    if INPUTS.get().is_some() {
        return Ok(());
    }
    let inputs = prepare_inputs(image, lookup)?;
    match prepare_placeholder(image, &inputs) {
        Ok(placeholder) => {
            let _ = PLACEHOLDER.set(placeholder);
        }
        Err(err) => crate::log(&format!("settings: input placeholders unavailable: {err}")),
    }
    INPUTS
        .set(inputs)
        .map_err(|_| "text inputs already prepared".to_owned())
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn prepare_picker_inputs(image: &Image) -> Result<(), String> {
    if INPUTS.get().is_some() {
        return Ok(());
    }
    let section = super::locate::section_renderer(image)?;
    let modals = modals(image, section)?;
    prepare_text_inputs(image, modals.entity?.lookup)
}

pub fn prepare_modals(image: &Image, settings_section: usize) -> Result<(), String> {
    let modals = modals(image, settings_section)?;
    let api = modals.api;
    match confirm_body(image, &modals) {
        Ok(confirm) => {
            let _ = CONFIRM.set(confirm);
        }
        Err(err) => crate::log(&format!("settings: info modals unavailable: {err}")),
    }
    match prepare_scope(image) {
        Ok(scope) => {
            let _ = SCOPE.set(scope);
        }
        Err(err) => crate::log(&format!("settings: account scope unavailable: {err}")),
    }
    match prepare_avatars(image) {
        Ok(avatars) => {
            let _ = AVATARS.set(avatars);
        }
        Err(err) => crate::log(&format!("settings: native avatars unavailable: {err}")),
    }
    match prepare_profile(image, api) {
        Ok(profile) => {
            let _ = PROFILE.set(profile);
        }
        Err(err) => crate::log(&format!("settings: profiles unavailable: {err}")),
    }
    match prepare_tooltip(image) {
        Ok(tooltip) => {
            let _ = TOOLTIP.set(tooltip);
        }
        Err(err) => crate::log(&format!("settings: tooltips unavailable: {err}")),
    }
    match &modals.entity {
        Ok(entity) => {
            if let Err(err) = prepare_text_inputs(image, entity.lookup) {
                crate::log(&format!("settings: text inputs unavailable: {err}"));
            }
        }
        Err(err) => crate::log(&format!("settings: {err}, so {NEEDS_ENTITY_READ} are off")),
    }
    match BASICS
        .get()
        .ok_or_else(|| "GPUI builders not located".to_owned())
        .and_then(|basics| prepare_views(image, api, basics.into_any))
    {
        Ok(views) => {
            let _ = VIEWS.set(views);
        }
        Err(err) => crate::log(&format!("settings: view modals unavailable: {err}")),
    }
    // SAFETY: `modals.update` is Phoenix's 6-arg `App::update_entity` with standard C ABI;
    // `detour_update_entity` passively captures the Workspace entity ID and forwards all arguments.
    match unsafe {
        crate::utils::hook::Hook::install(modals.update, detour_update_entity as *const () as usize, &UPDATE_TRAMP)
    } {
        Ok(hook) => {
            std::mem::forget(hook);
            crate::log(&format!(
                "modals: hooked App::update_entity at {:#x} for live Workspace capture",
                modals.update - image.base
            ));
        }
        Err(err) => crate::log(&format!("modals: live Workspace capture hook skipped: {err}")),
    }
    MODALS.set(modals).map_err(|_| "modals already prepared".to_owned())
}

const NEEDS_ENTITY_READ: &str =
    "the plugin info and settings modals, with the native avatars, profile opening and text inputs inside them";

fn entity_read() -> Option<&'static EntityRead> {
    MODALS.get()?.entity.as_ref().ok()
}

// For a settings page that uses text inputs, like our modal does.
pub fn with_window<R>(app: *mut c_void, window: *mut c_void, render: impl FnOnce() -> R) -> R {
    RENDER_APP.store(app as usize, Ordering::Relaxed);
    RENDER_WINDOW.store(window as usize, Ordering::Relaxed);
    let rendered = render();
    RENDER_APP.store(0, Ordering::Relaxed);
    RENDER_WINDOW.store(0, Ordering::Relaxed);
    rendered
}

pub fn render_app() -> *mut c_void {
    RENDER_APP.load(Ordering::Relaxed) as *mut c_void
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
        *WEAK.lock().unwrap_or_else(|err| err.into_inner()) = handle.cast::<[u8; 0x20]>().read_unaligned();
    }
}

unsafe fn set_field_placeholder(inputs: &Inputs, state: *mut u8, placeholder: &'static str) {
    let Some(&setter) = PLACEHOLDER.get() else { return };
    let mut moved = InputBuffer([0; 0x400]);
    // SAFETY: the caller supplies a live FieldState. The validated setter moves
    // it to this buffer and stores a borrowed SharedString from the static label.
    unsafe {
        #[cfg(not(target_arch = "aarch64"))]
        {
            let set: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(setter);
            set(moved.0.as_mut_ptr(), state, placeholder.as_ptr(), placeholder.len());
        }
        #[cfg(target_arch = "aarch64")]
        arm64::call_sret(
            setter,
            moved.0.as_mut_ptr(),
            [
                state as usize,
                placeholder.as_ptr() as usize,
                placeholder.len(),
                0,
                0,
                0,
                0,
                0,
            ],
        );
        std::ptr::copy_nonoverlapping(moved.0.as_ptr(), state, inputs.field_size);
    }
}

fn create_field(inputs: &Inputs, app: usize, window: usize, value: &str, placeholder: &'static str) -> Option<Field> {
    // SAFETY: the native FieldState is created with the current App and Window and the located setters consume its
    // verified buffer. The value setter copies the value, the placeholder setter keeps a pointer, so it is 'static.
    unsafe {
        let mut handle = [0u8; 0x20];
        #[cfg(not(target_arch = "aarch64"))]
        {
            let new: extern "C" fn(*mut u8, usize, usize) = transmute(inputs.field_new);
            new(handle.as_mut_ptr(), app, window);
        }
        #[cfg(target_arch = "aarch64")]
        arm64::call_sret(inputs.field_new, handle.as_mut_ptr(), [app, window, 0, 0, 0, 0, 0, 0]);
        let [generation, slot] = [0, 4].map(|at| u32::from_le_bytes(handle[at..at + 4].try_into().unwrap()));
        let lookup: extern "C" fn(usize, u32, u32) -> *mut u8 = transmute(inputs.lookup.function);
        let state = lookup(app + inputs.lookup.entities, generation, slot);
        if state.is_null() {
            return None;
        }
        let mut moved = InputBuffer([0; 0x400]);
        #[cfg(not(target_arch = "aarch64"))]
        {
            let set: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(inputs.field_value);
            set(moved.0.as_mut_ptr(), state, value.as_ptr(), value.len());
        }
        #[cfg(target_arch = "aarch64")]
        arm64::call_sret(
            inputs.field_value,
            moved.0.as_mut_ptr(),
            [state as usize, value.as_ptr() as usize, value.len(), 0, 0, 0, 0, 0],
        );
        std::ptr::copy_nonoverlapping(moved.0.as_ptr(), state, inputs.field_size);
        if !placeholder.is_empty() {
            set_field_placeholder(inputs, state, placeholder);
        }
        Some(Field {
            handle,
            text: value.to_owned(),
            value: Some(value.to_owned()),
            oversize_reported: false,
            placeholder,
        })
    }
}

impl Gpui {
    // Phoenix's own avatar for a user it has cached, at a Mana size index (1 = 20px).
    // Only inside our modal's render, which provides the app.
    pub fn native_avatar(&self, user: u64, name: &str, size: u8) -> Option<Div> {
        let built = self.build_native_avatar(user, name, size);
        let outcome = built.as_ref().map_or_else(|&outcome| outcome, |_| AvatarOutcome::Built);
        let bit = 1u8 << outcome as u8;
        if AVATAR_OUTCOMES.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
            crate::log(&format!("settings: native avatar for {user} {}", outcome.describe()));
        }
        built.ok()
    }

    fn build_native_avatar(&self, user: u64, name: &str, size: u8) -> Result<Div, AvatarOutcome> {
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
        let basics = BASICS.get().unwrap();
        // SAFETY: the same calls Phoenix's user avatar helper makes, on our buffers. The
        // URL String comes from Phoenix and image_from_string consumes it. The avatar
        // constructor copies the name, so it only has to live for the call.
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
            #[cfg(not(target_arch = "aarch64"))]
            {
                let avatar_url: extern "C" fn(*mut u64, u64, u64, u64, usize, *const Options) = transmute(avatars.url);
                avatar_url(url.as_mut_ptr(), user, 0, 0, entry + 0x20, &options);
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                avatars.url,
                url.as_mut_ptr().cast(),
                [
                    user as usize,
                    0,
                    0,
                    entry + 0x20,
                    &options as *const Options as usize,
                    0,
                    0,
                    0,
                ],
            );
            if url[0] == u64::MAX {
                return Err(AvatarOutcome::NotCached);
            }
            let image: extern "C" fn(*mut u64) -> usize = transmute(avatars.image);
            let flag: extern "C" fn(usize, u8) -> usize = transmute(avatars.image_flag);
            let source = flag(image(url.as_mut_ptr()), 1);
            let (mut avatar, mut built) = (AvatarBuffer([0; 0x200]), AvatarBuffer([0; 0x200]));
            #[cfg(not(target_arch = "aarch64"))]
            {
                let new: extern "C" fn(*mut u8, *const u8, usize) = transmute(avatars.new);
                new(avatar.0.as_mut_ptr(), name.as_ptr(), name.len());
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                avatars.new,
                avatar.0.as_mut_ptr(),
                [name.as_ptr() as usize, name.len(), 0, 0, 0, 0, 0, 0],
            );
            avatar.0[avatars.size] = size;
            let mut element = [0u64; 4];
            #[cfg(not(target_arch = "aarch64"))]
            {
                let set_source: extern "C" fn(*mut u8, *mut u8, usize) = transmute(avatars.source);
                set_source(built.0.as_mut_ptr(), avatar.0.as_mut_ptr(), source);
                let into_any: extern "C" fn(*mut u64, *mut u8) = transmute(avatars.into_any);
                into_any(element.as_mut_ptr(), built.0.as_mut_ptr());
            }
            #[cfg(target_arch = "aarch64")]
            {
                arm64::call_sret(
                    avatars.source,
                    built.0.as_mut_ptr(),
                    [avatar.0.as_mut_ptr() as usize, source, 0, 0, 0, 0, 0, 0],
                );
                arm64::call_sret(
                    avatars.into_any,
                    element.as_mut_ptr().cast(),
                    [built.0.as_mut_ptr() as usize, 0, 0, 0, 0, 0, 0, 0],
                );
            }
            let mut div = self.div();
            let push: extern "C" fn(*mut u8, *mut u64) = transmute(basics.push);
            push(div.0.as_mut_ptr().add(basics.children), element.as_mut_ptr());
            Ok(div)
        }
    }

    // A Mana text input showing value, or placeholder while empty. edited gets the text
    // after each change the user makes. Only inside our modal's render, which provides
    // the app and window.
    #[cfg(windows)]
    pub(crate) fn prepare_text_input(&self, id: &'static str, value: &str, placeholder: &'static str) {
        let (app, window) = (
            RENDER_APP.load(Ordering::Relaxed),
            RENDER_WINDOW.load(Ordering::Relaxed),
        );
        let Some(inputs) = INPUTS.get() else { return };
        if app != 0
            && window != 0
            && let Some(field) = create_field(inputs, app, window, value, placeholder)
        {
            FIELDS.lock().unwrap_or_else(|err| err.into_inner()).insert(id, field);
        }
    }

    #[cfg(windows)]
    pub(crate) fn prepared_search_input(
        &self,
        id: &'static str,
        value: &str,
        edited: fn(&'static str, &str),
    ) -> Option<(Div, bool)> {
        if !FIELDS.lock().unwrap_or_else(|err| err.into_inner()).contains_key(id) {
            return None;
        }
        self.text_input(|| self.div(), id, value, "", edited)
            .map(|input| (input, false))
    }

    pub fn text_input(
        &self,
        parent: impl FnOnce() -> Div,
        id: &'static str,
        value: &str,
        placeholder: &'static str,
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
        let mut fields = FIELDS.lock().unwrap_or_else(|err| err.into_inner());
        let mut changed = None;
        let mut out = Div([0; 0x88]);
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
                let text = match SharedString::bytes_at(state.add(inputs.value_at), MAX_FIELD_TEXT_BYTES) {
                    Ok(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                    Err(SharedStringRefusal::TooLong { len }) => {
                        let first = !std::mem::replace(&mut field.oversize_reported, true);
                        drop(fields);
                        if first {
                            crate::log(&format!(
                                "settings: text input {id} not drawn, its text is {len} bytes, over the {MAX_FIELD_TEXT_BYTES} byte cap"
                            ));
                        }
                        return None;
                    }
                    Err(SharedStringRefusal::UnknownTag | SharedStringRefusal::NullPointer) => return None,
                };
                if placeholder != field.placeholder {
                    field.placeholder = placeholder;
                    set_field_placeholder(inputs, state, placeholder);
                }
                if text != field.text {
                    field.text = text.clone();
                    field.value = None;
                    changed = Some(text);
                } else if field.value.get_or_insert_with(|| value.to_owned()).as_str() != value {
                    // Changed elsewhere, like Reset. The editor only takes a value when created.
                    fields.remove(id);
                }
            }
            if !fields.contains_key(id) {
                fields.insert(id, create_field(inputs, app, window, value, placeholder)?);
            }
            let mut input = InputBuffer([0; 0x400]);
            let mut parent = parent();
            #[cfg(not(target_arch = "aarch64"))]
            {
                let new: extern "C" fn(*mut u8, *const [u8; 0x20]) = transmute(inputs.input_new);
                new(input.0.as_mut_ptr(), &fields[id].handle);
                let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(inputs.input_child);
                child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), input.0.as_mut_ptr());
            }
            #[cfg(target_arch = "aarch64")]
            {
                arm64::call_sret(
                    inputs.input_new,
                    input.0.as_mut_ptr(),
                    [&fields[id].handle as *const [u8; 0x20] as usize, 0, 0, 0, 0, 0, 0, 0],
                );
                arm64::call_sret(
                    inputs.input_child,
                    out.0.as_mut_ptr(),
                    [
                        parent.0.as_mut_ptr() as usize,
                        input.0.as_mut_ptr() as usize,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
            }
        }
        drop(fields);
        if let Some(text) = changed {
            edited(id, &text);
        }
        Some(out)
    }

    // Shows the user's name as a tooltip and opens their profile on click.
    pub fn profile_button(&self, parent: impl FnOnce() -> Div, id: &'static str, text: &str, user: u64) -> Option<Div> {
        let &(tooltip, position) = TOOLTIP.get()?;
        let controls = CONTROLS.get().unwrap();
        let builders = &controls.builders;
        if tooltip + size_of::<SharedString>() > builders.button_size || position >= builders.button_size {
            return None;
        }
        let mut button = Button([0; 0x400]);
        let mut out = Div([0; 0x88]);
        let label = SharedString::new("\u{2003}");
        // SAFETY: prepared builders consume native button and div buffers. On a fresh
        // button both tooltip fields are None, so writing them drops nothing. The tooltip
        // text field is an owned Option<SharedString> the button drops, so it takes ours.
        unsafe {
            #[cfg(not(target_arch = "aarch64"))]
            {
                let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(builders.button_new);
                new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &label);
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                builders.button_new,
                button.0.as_mut_ptr(),
                [
                    id.as_ptr() as usize,
                    id.len(),
                    &label as *const SharedString as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
            button
                .0
                .as_mut_ptr()
                .add(tooltip)
                .cast::<SharedString>()
                .write_unaligned(SharedString::owned(text));
            button.0[position] = 0;
            button.0[builders.button_variant] = 3;
            button.0[controls.button_scale] = 1;
            self.callback(
                button.0.as_mut_ptr().add(builders.button_click),
                [user as usize, 0, 0],
                &PROFILE_CALLBACK,
            );
            let mut parent = parent();
            #[cfg(not(target_arch = "aarch64"))]
            {
                let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
                child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                BASICS.get().unwrap().div_child_button,
                out.0.as_mut_ptr(),
                [
                    parent.0.as_mut_ptr() as usize,
                    button.0.as_mut_ptr() as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }
        Some(out)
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
        let controls = CONTROLS.get().unwrap();
        let builders = &controls.builders;
        let mut button = Button([0; 0x400]);
        let mut out = Div([0; 0x88]);
        let text = SharedString::new("\u{2003}");
        // SAFETY: prepared builders consume native button and div buffers.
        unsafe {
            #[cfg(not(target_arch = "aarch64"))]
            {
                let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(builders.button_new);
                new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &text);
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                builders.button_new,
                button.0.as_mut_ptr(),
                [
                    id.as_ptr() as usize,
                    id.len(),
                    &text as *const SharedString as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
            button.0[builders.button_variant] = 3;
            button.0[controls.button_scale] = 1;
            self.callback(
                button.0.as_mut_ptr().add(builders.button_click),
                [content as usize, name.as_ptr() as usize, name.len()],
                &VIEW_CALLBACK,
            );
            let mut parent = parent();
            #[cfg(not(target_arch = "aarch64"))]
            {
                let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
                child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                BASICS.get().unwrap().div_child_button,
                out.0.as_mut_ptr(),
                [
                    parent.0.as_mut_ptr() as usize,
                    button.0.as_mut_ptr() as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }
        Some(out)
    }

    // A button that asks with Phoenix's confirm modal before running ask.action.
    // Needs remember_workspace on this page.
    #[allow(clippy::too_many_arguments)]
    pub fn confirm_button(
        &self,
        parent: impl FnOnce() -> Div,
        label: &'static str,
        variant: u8,
        size: u8,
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
            false,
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
        let controls = CONTROLS.get().unwrap();
        let builders = &controls.builders;
        let mut button = Button([0; 0x400]);
        let mut out = Div([0; 0x88]);
        let text = SharedString::new("\u{2003}");
        // SAFETY: prepared builders consume native button and div buffers.
        unsafe {
            #[cfg(not(target_arch = "aarch64"))]
            {
                let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(builders.button_new);
                new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &text);
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                builders.button_new,
                button.0.as_mut_ptr(),
                [
                    id.as_ptr() as usize,
                    id.len(),
                    &text as *const SharedString as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
            button.0[builders.button_variant] = 3;
            button.0[controls.button_scale] = 1;
            self.callback(
                button.0.as_mut_ptr().add(builders.button_click),
                [content as usize, name.as_ptr() as usize, name.len()],
                &INFO_CALLBACK,
            );
            let mut parent = parent();
            #[cfg(not(target_arch = "aarch64"))]
            {
                let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
                child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
            }
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                BASICS.get().unwrap().div_child_button,
                out.0.as_mut_ptr(),
                [
                    parent.0.as_mut_ptr() as usize,
                    button.0.as_mut_ptr() as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins, Size};

    #[test]
    fn forgetting_modal_inputs_keeps_the_others() {
        let field = || Field {
            handle: [0; 0x20],
            text: String::new(),
            value: None,
            oversize_reported: false,
            placeholder: "",
        };
        let mut fields = FIELDS.lock().unwrap();
        fields.insert("modal\x1fnobody\x1fname\x1finput", field());
        fields.insert("settings nobody", field());
        drop(fields);
        forget_text_inputs("modal\x1f");
        let fields = FIELDS.lock().unwrap();
        assert!(!fields.contains_key("modal\x1fnobody\x1fname\x1finput"));
        assert!(fields.contains_key("settings nobody"));
    }

    fn locates(variable: &str) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let m = modals(&image, super::super::locate::section_renderer(&image).unwrap()).unwrap();
        let entity = m.entity.clone().unwrap();
        let refused = |what: &str, refusal: String| -> ! { panic!("{variable}: {what}: {refusal}") };
        let mut pins = Pins::open(&image, "modal.functions");
        pins.pin("settings_offset", Offset(m.settings));
        pins.address("entity.read", entity.read);
        pins.address("entity.lookup", entity.lookup.function);
        pins.pin("entity.entities_offset", Offset(entity.lookup.entities));
        pins.pin("entity.workspace_offset", Offset(entity.workspace));
        pins.address("update", m.update);
        pins.address("api", m.api);
        pins.pin("confirm_offset", Offset(m.confirm));
        pins.address("builder", m.builder);
        pins.pin("body_offset", Offset(m.body));

        let (text, position) = prepare_tooltip(&image).unwrap_or_else(|refusal| refused("tooltip", refusal));
        pins.pin("tooltip.text_offset", Offset(text));
        pins.pin("tooltip.position_offset", Offset(position));

        let into_any = super::super::locate::basics(&image)
            .unwrap_or_else(|refusal| refused("basics", refusal))
            .into_any;
        let v = prepare_views(&image, m.api, into_any).unwrap_or_else(|refusal| refused("views", refusal));
        pins.pin("views.open_offset", Offset(v.open));
        pins.pin("views.close_offset", Offset(v.close));
        pins.address("views.upgrade", v.upgrade);
        pins.address("views.modal_new", v.modal_new);
        pins.address("views.modal_child", v.modal_child);
        pins.address("views.modal_any", v.modal_any);
        pins.pin("views.modal_size", Size(v.modal_size));
        pins.pin("views.on_close_offset", Offset(v.on_close));
        let size_offset = v
            .size_offset
            .unwrap_or_else(|| panic!("{variable}: views.size_offset not found"));
        pins.pin("views.size_offset", Offset(size_offset));

        match confirm_body(&image, &m).unwrap_or_else(|refusal| refused("confirm", refusal)) {
            Confirm::Records { cancel_drop, .. } => pins.address("confirm_body.cancel_drop", cancel_drop),
            Confirm::Labels { cancel, variant } => {
                pins.pin("confirm_body.cancel_offset", Offset(cancel));
                pins.pin("confirm_body.variant_offset", Offset(variant));
            }
        }

        let scope = prepare_scope(&image).unwrap_or_else(|refusal| refused("scope", refusal));
        pins.address("scope", scope);

        let a = prepare_avatars(&image).unwrap_or_else(|refusal| refused("avatars", refusal));
        pins.address("avatars.session", a.session);
        pins.address("avatars.url", a.url);
        pins.address("avatars.image", a.image);
        pins.address("avatars.image_flag", a.image_flag);
        pins.address("avatars.new", a.new);
        pins.address("avatars.source", a.source);
        pins.address("avatars.into_any", a.into_any);
        pins.pin("avatars.size_index_offset", Offset(a.size));

        let p = prepare_profile(&image, m.api).unwrap_or_else(|refusal| refused("profile", refusal));
        pins.pin("profile.slot_offset", Offset(p.slot));
        pins.address("profile.context", p.context);
        pins.pin("profile.flag_offset", Offset(p.flag));
        pins.address("profile.wrapper", p.wrapper);
        pins.address("profile.drop", profile_drop(&p).unwrap());

        let i = prepare_inputs(&image, entity.lookup).unwrap_or_else(|refusal| refused("inputs", refusal));
        pins.address("inputs.lookup", i.lookup.function);
        pins.address("inputs.field_new", i.field_new);
        pins.address("inputs.field_value", i.field_value);
        pins.address("inputs.input_new", i.input_new);
        pins.address("inputs.input_child", i.input_child);
        pins.pin("inputs.value_offset", Offset(i.value_at));
        pins.pin("inputs.field_size", Size(i.field_size));
        pins.pin(
            "inputs.input_size",
            Size(text_input_size(&image, i.input_child).unwrap()),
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
        fn content(_: &Gpui, _: &str) -> Div {
            Div([0; 0x88])
        }
        VIEWS.get_or_init(|| Views {
            open: 0,
            close: 0,
            upgrade: 0,
            unlock_shared_slow: None,
            modal_new: 0,
            modal_child: 0,
            modal_any: 0,
            modal_size: 0,
            on_close: 0,
            size_offset: None,
        });
        modals_without_an_entity_read();
        assert!(
            Gpui.modal_button(|| Div([0; 0x88]), "settings", "Plugin", content)
                .is_none()
        );
    }

    #[test]
    fn hides_the_info_button_without_an_entity_read() {
        fn content(_: &'static str) -> (&'static str, &'static str) {
            ("Plugin", "About.")
        }
        CONFIRM.get_or_init(|| Confirm::Records {
            cancel_drop: 0,
            payload_offset: 0,
        });
        modals_without_an_entity_read();
        assert!(Gpui.info_button(|| Div([0; 0x88]), "info", "Plugin", content).is_none());
    }

    fn modals_without_an_entity_read() {
        let modals = MODALS.get_or_init(|| Modals {
            settings: 0,
            entity: Err("no entity read".to_owned()),
            update: 0,
            api: 0,
            confirm: 0,
            builder: 0,
            wrapper: 0,
            body: 0,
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

    #[test]
    fn locates_modal_functions() {
        locates("EQUICORD_TEST_PE");
    }

    #[test]
    fn locates_linux_modal_functions() {
        locates("EQUICORD_TEST_ELF");
    }

    #[test]
    fn locates_macos_modal_functions() {
        locates("EQUICORD_TEST_MACHO");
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

    #[test]
    fn locates_the_placeholder_setter() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let m = modals(&image, super::super::locate::section_renderer(&image).unwrap()).unwrap();
            let inputs = prepare_inputs(&image, m.entity.unwrap().lookup).unwrap();
            let setter = prepare_placeholder(&image, &inputs).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "modal.placeholder").address("setter", setter);
        }
    }
}
