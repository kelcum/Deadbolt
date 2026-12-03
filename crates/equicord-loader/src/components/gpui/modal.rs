use core::ffi::c_void;
use core::mem::transmute;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};

use super::locate::abi;
use super::{anchor, direct_calls, Button, Callback, CallbackVtable, Div, Gpui, SharedString, BASICS, CONTROLS};
use crate::utils::image::Image;

struct Modals {
    settings: usize,
    read: usize,
    workspace: usize,
    update: usize,
    api: usize,
    confirm: usize,
    builder: usize,
    cancel: usize,
    variant: usize,
}

// A view modal: our own AnyView whose render fn wraps our Div in Phoenix's Modal.
// See docs/re/view-modal.md.
struct Views {
    open: usize,
    close: usize,
    upgrade: usize,
    modal_new: usize,
    modal_child: usize,
    modal_any: usize,
    modal_size: usize,
    on_close: usize,
}

#[repr(C, align(16))]
struct ModalBuffer([u8; 0x400]);

type Content = fn(&Gpui, &'static str) -> Div;

static MODALS: OnceLock<Modals> = OnceLock::new();
static VIEWS: OnceLock<Views> = OnceLock::new();
// Mana Button tooltip text (Option<SharedString>) and position (Option<u8>) offsets.
static TOOLTIP: OnceLock<(usize, usize)> = OnceLock::new();
// Phoenix's account window scope key fn: {app, entity id} -> (u64, u64) in rax:rdx.
static SCOPE: OnceLock<usize> = OnceLock::new();
// The profile card's View Full Profile: the app API slot that opens a user's full
// profile, the builder of its context argument and the context's "not from a popout"
// flag, and the wrapper Phoenix calls the slot through. See docs/re/user-profile.md.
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
// Mana's text input: a FieldState entity that owns the text and a TextInput element
// built from it on every render. See docs/re/text-input.md.
struct Inputs {
    lookup: usize,
    field_new: usize,
    field_value: usize,
    value_at: usize,
    field_size: usize,
    input_new: usize,
    input_child: usize,
}
static INPUTS: OnceLock<Inputs> = OnceLock::new();
// The strong FieldState handle is never dropped, so the entity keeps its text and focus.
struct Field {
    handle: [u8; 0x20],
    text: String,
    value: Option<String>,
}
static FIELDS: Mutex<BTreeMap<&'static str, Field>> = Mutex::new(BTreeMap::new());
#[repr(C, align(16))]
struct InputBuffer([u8; 0x200]);
// The app and window while our modal renders, for content that reads Phoenix state.
static RENDER_APP: AtomicUsize = AtomicUsize::new(0);
static RENDER_WINDOW: AtomicUsize = AtomicUsize::new(0);
static WORKSPACE: AtomicU64 = AtomicU64::new(0);
// Byte copy of the settings view's api Workspace handle, refreshed on every settings render.
static WEAK: Mutex<[u8; 0x20]> = Mutex::new([0; 0x20]);
static SHOWN: Mutex<Option<(&'static str, Content)>> = Mutex::new(None);
const WORKSPACE_TYPE: &str = "discord_desktop_app_api::workspace::Workspace";

static INFO_CALLBACK: CallbackVtable = CallbackVtable::new(on_info as *const c_void);
static CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_close as *const c_void);
static OPEN_CALLBACK: CallbackVtable = CallbackVtable::new(on_workspace as *const c_void);
static VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_view as *const c_void);
static OPEN_VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_open_view as *const c_void);
static VIEW_CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_view_close as *const c_void);
static CLOSE_VIEW_CALLBACK: CallbackVtable = CallbackVtable::new(on_close_view as *const c_void);
static PROFILE_CALLBACK: CallbackVtable = CallbackVtable::new(on_profile as *const c_void);

unsafe extern "C" fn on_info(action: *const [usize; 3], _event: *const c_void, _window: *mut c_void, app: *mut c_void) {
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
    let mut strings = [SharedString::new(title), SharedString::new(message)];
    let name = "discord_desktop_app_api::workspace::Workspace";
    // SAFETY: update_entity leases the workspace and calls our closure with it and the app.
    unsafe {
        let update: extern "C" fn(*mut c_void, *const u64, *const u8, usize, *mut SharedString, *const CallbackVtable) =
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
    strings: *const [SharedString; 2],
    workspace: *mut c_void,
    _vtable: *const c_void,
    app: *mut c_void,
) {
    let modals = MODALS.get().unwrap();
    let mut body = [0u8; 0x100];
    let mut close = [0usize; 2];
    // SAFETY: the confirm body builder and the app API slot take these buffers and the leased workspace.
    unsafe {
        let [title, message] = *strings;
        let builder: extern "C" fn(*mut u8, *const SharedString, *const SharedString, *const SharedString) =
            transmute(modals.builder);
        builder(body.as_mut_ptr(), &title, &message, &SharedString::new("Close"));
        body[modals.cancel] = 0xff; // None hides the cancel button.
        body[modals.variant] = 0;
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
    let Some(open) = api_slot(app, profile.slot) else {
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
    let code = image.code()?;
    let bytes = code.read(code.base, code.size)?;
    let slots = image.pointer_refs(profile.wrapper);
    // Other callers pass the view on instead; the drop is the call whose first argument
    // `lea` names the same stack slot the wrapper returned into. Linux calls through the GOT.
    let mut drops: Vec<usize> = memchr::memchr2_iter(0xE8, 0xFF, bytes)
        .filter(|&at| at + 6 <= bytes.len())
        .map(|at| code.base + at)
        .filter(|&at| match image.read(at, 2) {
            Some([0xE8, _]) => (at + 5).wrapping_add(image.read_i32(at + 1) as usize) == profile.wrapper,
            Some([0xFF, 0x15]) => slots.contains(&(at + 6).wrapping_add(image.read_i32(at + 2) as usize)),
            _ => false,
        })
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
            if next == 0 || slot(&after[next - 1]) != Some(sret) {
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

// Direct calls of target and, on Linux, calls through its GOT slot.
fn callers(image: &Image, target: usize) -> Vec<usize> {
    let slots = image.pointer_refs(target);
    let mut callers = image.call_refs(target);
    if let Some(code) = image.code().filter(|_| !slots.is_empty()) {
        let bytes = code.read(code.base, code.size).unwrap_or_default();
        for at in memchr::memchr_iter(0xFF, &bytes[..bytes.len().saturating_sub(6)]) {
            let rel = i32::from_le_bytes([bytes[at + 2], bytes[at + 3], bytes[at + 4], bytes[at + 5]]) as usize;
            if bytes[at + 1] == 0x15 && slots.contains(&(code.base + at + 6).wrapping_add(rel)) {
                callers.push(code.base + at);
            }
        }
    }
    callers
}

fn api_slot(app: *mut c_void, slot: usize) -> Option<usize> {
    // SAFETY: the getter returns null off the main thread or before the table is filled.
    unsafe {
        let api: extern "C" fn(*mut c_void) -> *const u8 = transmute(MODALS.get()?.api);
        let table = api(app);
        (!table.is_null()).then(|| table.add(slot).cast::<usize>().read())
    }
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
    let Some(open) = api_slot(app, views.open) else { return };
    let weak = *WEAK.lock().unwrap_or_else(|err| err.into_inner());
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
}

unsafe extern "C" fn render_view(sret: *mut u8, _view: *const u8, window: *mut c_void, _app: *mut c_void) -> *mut u8 {
    let views = VIEWS.get().unwrap();
    let (name, content) = SHOWN
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .unwrap_or(("", |g, _| g.div()));
    let mut modal = ModalBuffer([0; 0x400]);
    let mut built = ModalBuffer([0; 0x400]);
    RENDER_APP.store(_app as usize, Ordering::Relaxed);
    RENDER_WINDOW.store(window as usize, Ordering::Relaxed);
    let mut body = content(&Gpui, name);
    RENDER_APP.store(0, Ordering::Relaxed);
    RENDER_WINDOW.store(0, Ordering::Relaxed);
    // SAFETY: the Modal builders move their inputs; both buffers fit the Modal.
    unsafe {
        let new: extern "C" fn(*mut u8, *const SharedString) = transmute(views.modal_new);
        new(modal.0.as_mut_ptr(), &SharedString::new(name));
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
    let Some(close) = api_slot(app, VIEWS.get().unwrap().close) else {
        return;
    };
    // SAFETY: the close slot takes the leased api Workspace and the app.
    let close: extern "C" fn(*mut c_void, *mut c_void) = unsafe { transmute(close) };
    close(workspace, app);
}

fn located(image: &Image, file: &[u8], line: u32, col: u32) -> Result<usize, String> {
    let sites: Vec<usize> = image
        .location(file, line, col)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    match sites.as_slice() {
        [site] => Ok(*site),
        _ => Err(format!(
            "{}:{line}:{col} not unique ({} leas)",
            String::from_utf8_lossy(file),
            sites.len()
        )),
    }
}

// The DM panel's View Full Profile computes the account window's host key with the
// call right before a wrapper around an app API slot.
fn prepare_scope(image: &Image, api: usize) -> Result<usize, String> {
    // The string has several leas; this one leads to the wrapper.
    let scopes: Vec<usize> = image
        .find(b"dm-profile-view-full")
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
        .filter_map(|site| {
            let calls = direct_calls(image, site, 0x100, false).ok()?;
            let at = calls.iter().position(|&call| {
                direct_calls(image, call, 0x80, false).is_ok_and(|calls| calls.first() == Some(&api))
            })?;
            calls.get(at.checked_sub(1)?).copied()
        })
        .collect();
    let [scope] = scopes[..] else {
        return Err(format!("profile host key fn not unique ({} matches)", scopes.len()));
    };
    Ok(scope)
}

fn prepare_avatars(image: &Image) -> Result<Avatars, String> {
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
    let (Some(&(_, new)), [_, (_, from_string), (_, flag), (_, source), ..]) = (before.last(), after.as_slice()) else {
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
    if size >= 0x178 {
        return Err("Avatar layout changed".to_owned());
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
        url: image
            .function_start(located(image, b"media.rs", 2512, 24)?)
            .ok_or("avatar_url missing")?,
        image: *from_string,
        image_flag: *flag,
        new,
        source: *source,
        into_any,
        size,
    })
}

// The profile card's View Full Profile calls an app API slot through a wrapper that
// reads it right after the getter.
fn prepare_profile(image: &Image, api: usize) -> Result<Profile, String> {
    // The card builds the slot's context argument in the second call after this Location.
    let calls = direct_calls(image, located(image, b"render.rs", 2208, 47)?, 0x40, false)?;
    let [_, card, ..] = calls.as_slice() else {
        return Err("profile card calls missing".to_owned());
    };
    let [context] = direct_calls(image, *card, 0x80, true)?[..] else {
        return Err("profile context missing".to_owned());
    };
    // The click handler calls the wrapper right after the context builder.
    let wrappers: Vec<usize> = callers(image, context)
        .into_iter()
        .filter_map(|at| direct_calls(image, at, 0x40, true).ok()?.get(1).copied())
        .filter(|&call| direct_calls(image, call, 0x80, false).is_ok_and(|calls| calls.first() == Some(&api)))
        .collect();
    let [wrapper] = wrappers[..] else {
        return Err(format!("profile card wrapper not unique ({} matches)", wrappers.len()));
    };
    let instructions = code(image, wrapper, 0x80)?;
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
    // The context builder stores its has-context argument into out, then clears the flag.
    let body = code(image, context, 0x300)?;
    let store = |ins: &Instruction| {
        ins.mnemonic() == Mnemonic::Mov
            && ins.op0_kind() == OpKind::Memory
            && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
    };
    let flag = body
        .windows(2)
        .find(|pair| {
            store(&pair[0])
                && pair[0].op1_kind() == OpKind::Register
                && pair[0].memory_size() == MemorySize::UInt8
                && store(&pair[1])
                && pair[1].memory_base() == pair[0].memory_base()
                && pair[1].op1_kind() == OpKind::Immediate8
        })
        .ok_or("profile context flag missing")?[1]
        .memory_displacement64() as usize;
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

// Discord sets a tooltip on the devtools "Already subscribed" button with
// tooltip_text then tooltip; their stores give the field offsets.
fn prepare_tooltip(image: &Image) -> Result<(usize, usize), String> {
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

fn prepare_inputs(image: &Image, read: usize) -> Result<Inputs, String> {
    let (_, args32) = abi(image);
    // Entity::read looks the entity up before it checks the type.
    let lookup = *direct_calls(image, read, 0x20, false)?
        .first()
        .ok_or("entity lookup missing")?;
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
    let mut copies: Vec<(usize, usize)> = callers(image, state_new)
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
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_register() == Register::ECX
                && ins.op1_kind() == OpKind::Immediate32
        })
        .map(|ins| ins.immediate32() as usize)
        .ok_or("FieldState size missing")?;
    // Discord's text input story: its three fields, the layout, TextInput::new, label,
    // description, helper, then the Div child.
    let story = direct_calls(image, anchor(image, b"ti-helper")?, 0x260, false)?;
    let [_, _, _, _, _, _, _, _, input_new, _, _, _, input_child, ..] = story[..] else {
        return Err("text input story calls missing".to_owned());
    };
    let into_any = *direct_calls(image, input_child, 0x40, false)?
        .first()
        .ok_or("TextInput into AnyElement missing")?;
    let input_size = code(image, into_any, 0x20)?
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == args32[2] && ins.op1_kind() == OpKind::Immediate32
        })
        .map(|ins| ins.immediate32() as usize)
        .ok_or("TextInput size missing")?;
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

fn prepare_views(image: &Image, api: usize) -> Result<Views, String> {
    let (args, args32) = abi(image);
    // Download Apps builds its Modal: new, on_close, child, in that order.
    let footer = anchor(image, b"download-apps-footer")?;
    let calls = direct_calls(image, footer, 0x1a0, false)?;
    let [_, _, _, modal_new, setter, modal_child, ..] = calls.as_slice() else {
        return Err("Download Apps modal calls missing".to_owned());
    };
    let modal_size = code(image, *modal_child, 0x80)?
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_register() == Register::ECX
                && ins.op1_kind() == OpKind::Immediate32
                && ins.immediate32() < 0x10000
        })
        .map(|ins| ins.immediate32() as usize)
        .ok_or("Modal size missing")?;

    // The on_close setter stores the Rc and its vtable as a pair; the vtable's
    // call jumps to code that reads the close slot from the app API table.
    let mut lea = (Register::None, 0);
    let mut stores = Vec::new();
    for ins in code(image, *setter, 0x200)? {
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
    let (on_close, vtable) = stores
        .iter()
        .find_map(|&(at, _)| {
            stores
                .iter()
                .find(|&&(next, vtable)| next == at + 8 && vtable != 0)
                .map(|&(_, vtable)| (at, vtable))
        })
        .ok_or("Modal on_close field missing")?;
    let call = image
        .read(vtable + 0x20, 8)
        .map(|bytes| usize::from_le_bytes(bytes.try_into().unwrap()))
        .ok_or("on_close vtable outside image")?;
    let close_fn = match code(image, call, 9)?.as_slice() {
        [mov, jump, ..]
            if mov.mnemonic() == Mnemonic::Mov
                && mov.op0_register() == args[1]
                && mov.op1_register() == args[2]
                && jump.mnemonic() == Mnemonic::Jmp =>
        {
            if jump.is_ip_rel_memory_operand() {
                image
                    .read(jump.ip_rel_memory_address() as usize, 8)
                    .map(|slot| usize::from_le_bytes(slot.try_into().unwrap()))
                    .ok_or("on_close shim outside image")?
            } else {
                jump.near_branch_target() as usize
            }
        }
        _ => return Err("on_close shim changed".to_owned()),
    };
    let close_code = code(image, close_fn, 0x200)?;
    let getter = close_code
        .iter()
        .position(|ins| direct_calls(image, ins.ip() as usize, ins.len(), false).is_ok_and(|calls| calls == [api]))
        .ok_or("close getter missing")?;
    let close = close_code[getter..]
        .iter()
        .find(|ins| {
            (ins.mnemonic() == Mnemonic::Call || ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::RAX)
                && ins.memory_base() == Register::RAX
        })
        .ok_or("close slot missing")?
        .memory_displacement64() as usize;

    // Every view modal wrapper loads the open slot right before the type name.
    let mut opens: Vec<usize> = image
        .find(b"discord_desktop_user_settings::nav::download_apps::DownloadAppsModal")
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
    // Modal into AnyElement first copies the Modal into the element, then names its type.
    let mut converts: Vec<usize> = image
        .find(b"mana_html::hosted::modal::Modal")
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
        .filter_map(|site| {
            let start = image.function_start(site)?;
            let body = code(image, start, site - start).ok()?;
            let copy = body.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
            body[..copy]
                .iter()
                .any(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.op0_register() == args32[2]
                        && ins.op1_kind() == OpKind::Immediate32
                        && ins.immediate32() as usize == modal_size
                })
                .then_some(start)
        })
        .collect();
    converts.dedup();
    let [modal_any] = converts[..] else {
        return Err(format!("Modal into AnyElement not unique ({} matches)", converts.len()));
    };

    let views = Views {
        open,
        close,
        upgrade,
        modal_new: *modal_new,
        modal_child: *modal_child,
        modal_any,
        modal_size,
        on_close,
    };
    if views.modal_size > size_of::<ModalBuffer>()
        || views.on_close + 0x10 > views.modal_size
        || open > 0x4000
        || close > 0x4000
    {
        return Err("view modal layout changed".to_owned());
    }
    Ok(views)
}

fn code(image: &Image, start: usize, len: usize) -> Result<Vec<Instruction>, String> {
    let bytes = image.read(start, len).ok_or("modal code outside image")?;
    Ok(Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect())
}

fn modals(image: &Image, settings_section: usize) -> Result<Modals, String> {
    let (args, _) = abi(image);
    // The settings section reads its user view entity, clones the view's
    // workspace handle and updates that view through update_entity.
    let section = code(image, settings_section, 0x1000)?;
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
            let body = code(image, pair[1].1, 13).ok()?;
            let [offset, jump, ..] = body.as_slice() else {
                return None;
            };
            (jump.mnemonic() == Mnemonic::Jmp).then_some((pair[0].1, add(offset)?))
        })
        .ok_or("settings workspace handle missing")?;
    let updates: Vec<usize> = calls
        .iter()
        .filter(|&&(at, _)| {
            section[at.saturating_sub(3)..at].windows(2).any(|pair| {
                pair[0].mnemonic() == Mnemonic::Push
                    && pair[1].mnemonic() == Mnemonic::Pop
                    && pair[1].op0_register() == args[3]
            })
        })
        .map(|&(_, target)| target)
        .collect();
    let update = match updates.as_slice() {
        [first, rest @ ..] if rest.iter().all(|other| other == first) => *first,
        _ => return Err("settings update_entity not unique".to_owned()),
    };

    // Reset Voice and Video Settings builds a confirm body, then hands it to
    // the app API's confirm modal slot from its wrapper.
    let reset = anchor(image, b"RESET_VOICE_AND_VIDEO_SETTINGS")?;
    let (builder, api, confirm, body) = direct_calls(image, reset, 0x100, false)?
        .into_iter()
        .find_map(|opener| {
            let calls = direct_calls(image, opener, 0x80, false).ok()?;
            let [builder, wrapper, ..] = calls.as_slice() else {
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
            let body = rest.windows(2).find(|pair| {
                pair[0].mnemonic() == Mnemonic::Push
                    && pair[1].mnemonic() == Mnemonic::Pop
                    && pair[1].op0_register() == Register::RCX
            })?[0]
                .immediate8to64() as usize;
            Some((*builder, api, confirm, body))
        })
        .ok_or("confirm modal API missing")?;
    let builder_code = code(image, builder, 0x100)?;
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
    if cancel + size_of::<SharedString>() > variant || variant >= body || body > 0x100 || confirm > 0x4000 {
        return Err("confirm modal layout changed".to_owned());
    }
    Ok(Modals {
        settings,
        read,
        workspace,
        update,
        api,
        confirm,
        builder,
        cancel,
        variant,
    })
}

pub fn prepare_modals(image: &Image, settings_section: usize) -> Result<(), String> {
    let modals = modals(image, settings_section)?;
    let (api, read) = (modals.api, modals.read);
    match prepare_scope(image, api) {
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
    match prepare_inputs(image, read) {
        Ok(inputs) => {
            let _ = INPUTS.set(inputs);
        }
        Err(err) => crate::log(&format!("settings: text inputs unavailable: {err}")),
    }
    match prepare_views(image, api) {
        Ok(views) => {
            let _ = VIEWS.set(views);
        }
        Err(err) => crate::log(&format!("settings: view modals unavailable: {err}")),
    }
    MODALS.set(modals).map_err(|_| "modals already prepared".to_owned())
}

pub fn remember_workspace(view: *const u8, app: *mut c_void) {
    let Some(modals) = MODALS.get() else { return };
    // SAFETY: the settings section reads this entity field and its workspace handle the same way.
    unsafe {
        let entity = view.add(modals.settings);
        if entity.cast::<u32>().read_unaligned() == 0 {
            return;
        }
        let read: extern "C" fn(*const u8, *mut c_void) -> *const u8 = transmute(modals.read);
        let handle = read(entity, app).add(modals.workspace);
        WORKSPACE.store(handle.cast::<u64>().read_unaligned(), Ordering::Relaxed);
        *WEAK.lock().unwrap_or_else(|err| err.into_inner()) = handle.cast::<[u8; 0x20]>().read_unaligned();
    }
}

impl Gpui {
    // Phoenix's own avatar for a user it has cached, at a Mana size index (1 = 20px).
    // Only inside our modal's render, which provides the app.
    pub fn native_avatar(&self, user: u64, name: &'static str, size: u8) -> Option<Div> {
        #[repr(C)]
        struct Options {
            px: u32,
            scale: f32,
            flags: u16,
        }
        #[repr(C, align(16))]
        struct AvatarBuffer([u8; 0x200]);

        let (avatars, &scope) = (AVATARS.get()?, SCOPE.get()?);
        let (app, id) = (RENDER_APP.load(Ordering::Relaxed), WORKSPACE.load(Ordering::Relaxed));
        if app == 0 || id == 0 {
            return None;
        }
        let basics = BASICS.get().unwrap();
        let mut div = self.div();
        // SAFETY: the same calls Phoenix's user avatar helper makes, on our buffers. The
        // URL String comes from Phoenix and image_from_string consumes it.
        unsafe {
            let mut key = [0u64; 2];
            eq_call_pair(&[app as u64, id], scope, &mut key);
            let session: extern "C" fn(u64, u64, usize) -> usize = transmute(avatars.session);
            let entry = session(key[0], key[1], app);
            if entry == 0 {
                return None;
            }
            let mut url = [0u64; 3];
            let options = Options {
                px: 80,
                scale: 1.0,
                flags: 0,
            };
            let avatar_url: extern "C" fn(*mut u64, u64, u64, u64, usize, *const Options) = transmute(avatars.url);
            avatar_url(url.as_mut_ptr(), user, 0, 0, entry + 0x20, &options);
            if url[0] == u64::MAX {
                return None;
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
            let mut element = [0u64; 4];
            let into_any: extern "C" fn(*mut u64, *mut u8) = transmute(avatars.into_any);
            into_any(element.as_mut_ptr(), built.0.as_mut_ptr());
            let push: extern "C" fn(*mut u8, *mut u64) = transmute(basics.push);
            push(div.0.as_mut_ptr().add(basics.children), element.as_mut_ptr());
        }
        Some(div)
    }

    // A Mana text input showing value. edited gets the text after each change the
    // user makes. Only inside our modal's render, which provides the app and window.
    pub fn text_input(
        &self,
        mut parent: Div,
        id: &'static str,
        value: &str,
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
        // its editor, so it still shows. Nothing leases the entity during our render.
        unsafe {
            let lookup: extern "C" fn(usize, u32, u32) -> *mut u8 = transmute(inputs.lookup);
            let state = |handle: &[u8; 0x20]| {
                let [generation, slot] = [0, 4].map(|at| u32::from_le_bytes(handle[at..at + 4].try_into().unwrap()));
                lookup(app + 0x28, generation, slot)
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
                let mut moved = InputBuffer([0; 0x200]);
                let set: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(inputs.field_value);
                set(moved.0.as_mut_ptr(), state, value.as_ptr(), value.len());
                std::ptr::copy_nonoverlapping(moved.0.as_ptr(), state, inputs.field_size);
                fields.insert(
                    id,
                    Field {
                        handle,
                        text: value.to_owned(),
                        value: Some(value.to_owned()),
                    },
                );
            }
            let mut input = InputBuffer([0; 0x200]);
            let new: extern "C" fn(*mut u8, *const [u8; 0x20]) = transmute(inputs.input_new);
            new(input.0.as_mut_ptr(), &fields[id].handle);
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(inputs.input_child);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), input.0.as_mut_ptr());
        }
        drop(fields);
        if let Some(text) = changed {
            edited(id, &text);
        }
        Some(out)
    }

    // Shows the user's name as a tooltip and opens their profile on click.
    pub fn profile_button(&self, mut parent: Div, id: &'static str, text: &'static str, user: u64) -> Option<Div> {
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
        // button both tooltip fields are None, so writing them drops nothing.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(builders.button_new);
            new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &label);
            button
                .0
                .as_mut_ptr()
                .add(tooltip)
                .cast::<SharedString>()
                .write_unaligned(SharedString::new(text));
            button.0[position] = 0;
            button.0[builders.button_variant] = 3;
            button.0[controls.button_scale] = 1;
            self.callback(
                button.0.as_mut_ptr().add(builders.button_click),
                [user as usize, 0, 0],
                &PROFILE_CALLBACK,
            );
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        Some(out)
    }

    // Opens Phoenix's modal with content(name) as its body.
    pub fn modal_button(&self, mut parent: Div, id: &'static str, name: &'static str, content: Content) -> Option<Div> {
        VIEWS.get()?;
        let controls = CONTROLS.get().unwrap();
        let builders = &controls.builders;
        let mut button = Button([0; 0x400]);
        let mut out = Div([0; 0x88]);
        let text = SharedString::new("\u{2003}");
        // SAFETY: prepared builders consume native button and div buffers.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(builders.button_new);
            new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &text);
            button.0[builders.button_variant] = 3;
            button.0[controls.button_scale] = 1;
            self.callback(
                button.0.as_mut_ptr().add(builders.button_click),
                [content as usize, name.as_ptr() as usize, name.len()],
                &VIEW_CALLBACK,
            );
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        Some(out)
    }

    pub fn info_button(
        &self,
        mut parent: Div,
        id: &'static str,
        name: &'static str,
        content: fn(&'static str) -> (&'static str, &'static str),
    ) -> Option<Div> {
        MODALS.get()?;
        let controls = CONTROLS.get().unwrap();
        let builders = &controls.builders;
        let mut button = Button([0; 0x400]);
        let mut out = Div([0; 0x88]);
        let text = SharedString::new("\u{2003}");
        // SAFETY: prepared builders consume native button and div buffers.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(builders.button_new);
            new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &text);
            button.0[builders.button_variant] = 3;
            button.0[controls.button_scale] = 1;
            self.callback(
                button.0.as_mut_ptr().add(builders.button_click),
                [content as usize, name.as_ptr() as usize, name.len()],
                &INFO_CALLBACK,
            );
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locates(
        variable: &str,
        expected_modals: [usize; 9],
        scope: usize,
        avatars: [usize; 7],
        profile: [usize; 5],
        inputs: [usize; 5],
        views: [usize; 8],
    ) {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            return;
        };
        let rva = |addr: usize| addr - image.base;
        let m = modals(
            &image,
            image.function_start(anchor(&image, b"set-devmode").unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(
            [
                m.settings,
                rva(m.read),
                m.workspace,
                rva(m.update),
                rva(m.api),
                m.confirm,
                rva(m.builder),
                m.cancel,
                m.variant
            ],
            expected_modals
        );
        assert_eq!(rva(prepare_scope(&image, m.api).unwrap()), scope);
        let a = prepare_avatars(&image).unwrap();
        assert_eq!(
            [a.session, a.url, a.image, a.image_flag, a.new, a.source, a.into_any].map(rva),
            avatars
        );
        assert_eq!(a.size, 0x176);
        let p = prepare_profile(&image, m.api).unwrap();
        assert_eq!(
            [
                p.slot,
                rva(p.context),
                p.flag,
                rva(p.wrapper),
                rva(profile_drop(&p).unwrap())
            ],
            profile
        );
        assert_eq!(prepare_tooltip(&image).unwrap(), (0x238, 0x321));
        let i = prepare_inputs(&image, m.read).unwrap();
        assert_eq!(
            [i.lookup, i.field_new, i.field_value, i.input_new, i.input_child].map(rva),
            inputs
        );
        assert_eq!((i.value_at, i.field_size), (0x78, 0x98));
        let v = prepare_views(&image, m.api).unwrap();
        assert_eq!(
            [
                v.open,
                v.close,
                rva(v.upgrade),
                rva(v.modal_new),
                rva(v.modal_child),
                rva(v.modal_any),
                v.modal_size,
                v.on_close
            ],
            views
        );
    }

    #[test]
    fn locates_modal_functions() {
        locates(
            "EQUICORD_TEST_PE",
            [
                0x2e0, 0x120902, 0x1d0, 0x8784dd0, 0x5c5df1d, 0x788, 0x87a1784, 0x48, 0x60,
            ],
            0xad2c93,
            [
                0x8de7b3a, 0x907af07, 0x8e9a4a2, 0x831e8d0, 0x9052e86, 0x883f020, 0x9d753a0,
            ],
            [0x928, 0x5c2195a, 0x51, 0x5c2ef8c, 0x48480],
            [0x876ffb0, 0xe481db0, 0x9053fcf, 0x8c947d0, 0x8cee80b],
            [0x778, 0x7c0, 0x8788c10, 0x9883b90, 0x5dc314d, 0x99724a0, 0x358, 0x208],
        );
    }

    #[test]
    fn locates_linux_modal_functions() {
        locates(
            "EQUICORD_TEST_ELF",
            [
                0x2e0, 0x95b3d17, 0x1d0, 0x153de5a0, 0x1269689b, 0x788, 0x125d3c09, 0x48, 0x60,
            ],
            0xa1ada02,
            [
                0x13534f28, 0x1354cbfc, 0x1270ae5f, 0x14353eb0, 0x132dbb37, 0x13621fa0, 0x14651cc0,
            ],
            [0x928, 0x1268bc47, 0x51, 0x126d77a6, 0x9dea0b2],
            [0x1539f570, 0x133ab2e6, 0x132e52d5, 0x144489d0, 0x133b80d5],
            [
                0x778, 0x7c0, 0x153f9e60, 0x135a8c40, 0x126fbbc0, 0x13d83810, 0x358, 0x208,
            ],
        );
    }
}
