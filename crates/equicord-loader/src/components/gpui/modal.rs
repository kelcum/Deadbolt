use core::ffi::c_void;
use core::mem::transmute;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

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

unsafe extern "C" fn on_info(action: *const [usize; 3], _event: *const c_void, _window: *mut c_void, app: *mut c_void) {
    // SAFETY: our GPUI closure captures a content handler and the &'static str it is called with.
    let (title, message) = unsafe {
        let [content, id, len] = *action;
        let content: fn(&'static str) -> (&'static str, &'static str) = transmute(content);
        content(std::str::from_utf8_unchecked(std::slice::from_raw_parts(id as *const u8, len)))
    };
    let (Some(modals), id) = (MODALS.get(), WORKSPACE.load(Ordering::Relaxed)) else { return };
    if id == 0 {
        return;
    }
    let mut strings = [SharedString::new(title), SharedString::new(message)];
    let name = "discord_desktop_app_api::workspace::Workspace";
    // SAFETY: update_entity leases the workspace and calls our closure with it and the app.
    unsafe {
        let update: extern "C" fn(*mut c_void, *const u64, *const u8, usize, *mut SharedString, *const CallbackVtable) =
            transmute(modals.update);
        update(app, &id, name.as_ptr(), name.len(), strings.as_mut_ptr(), &OPEN_CALLBACK);
    }
}

unsafe extern "C" fn on_workspace(strings: *const [SharedString; 2], workspace: *mut c_void, _vtable: *const c_void, app: *mut c_void) {
    let modals = MODALS.get().unwrap();
    let mut body = [0u8; 0x100];
    let mut close = [0usize; 2];
    // SAFETY: the confirm body builder and the app API slot take these buffers and the leased workspace.
    unsafe {
        let [title, message] = *strings;
        let builder: extern "C" fn(*mut u8, *const SharedString, *const SharedString, *const SharedString) = transmute(modals.builder);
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
        open(workspace, body.as_ptr(), close[0] as *mut Callback, &CLOSE_CALLBACK, app);
    }
}

unsafe extern "C" fn on_close(_action: *const usize, _window: *mut c_void, _app: *mut c_void) {}

fn update_workspace(app: *mut c_void, data: *mut c_void, vtable: &'static CallbackVtable) {
    let (Some(modals), id) = (MODALS.get(), WORKSPACE.load(Ordering::Relaxed)) else { return };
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

unsafe extern "C" fn on_open_view(_data: *mut c_void, workspace: *mut c_void, _vtable: *const c_void, app: *mut c_void) {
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
        open(workspace, &SharedString::new("equicord-plugin-modal"), view.as_ptr(), app);
    }
}

unsafe extern "C" fn render_view(sret: *mut u8, _view: *const u8, _window: *mut c_void, _app: *mut c_void) -> *mut u8 {
    let views = VIEWS.get().unwrap();
    let (name, content) = SHOWN.lock().unwrap_or_else(|err| err.into_inner()).unwrap_or(("", |g, _| g.div()));
    let mut modal = ModalBuffer([0; 0x400]);
    let mut built = ModalBuffer([0; 0x400]);
    let mut body = content(&Gpui, name);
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

unsafe extern "C" fn on_close_view(_data: *mut c_void, workspace: *mut c_void, _vtable: *const c_void, app: *mut c_void) {
    let Some(close) = api_slot(app, VIEWS.get().unwrap().close) else { return };
    // SAFETY: the close slot takes the leased api Workspace and the app.
    let close: extern "C" fn(*mut c_void, *mut c_void) = unsafe { transmute(close) };
    close(workspace, app);
}

fn signature(image: &Image, name: &str, text: &str) -> Result<usize, String> {
    let (bytes, mask): (Vec<u8>, Vec<bool>) =
        text.split_whitespace().map(|byte| u8::from_str_radix(byte, 16).map_or((0, false), |byte| (byte, true))).unzip();
    let code = image.code().ok_or("executable code range missing")?;
    match code.find_masked(&bytes, &mask).as_slice() {
        [found] => Ok(*found),
        found => Err(format!("{name} not unique ({} matches)", found.len())),
    }
}

fn prepare_views(image: &Image, api: usize) -> Result<Views, String> {
    // Download Apps builds its Modal: new, on_close, child, in that order.
    let footer = anchor(image, b"download-apps-footer")?;
    let calls = direct_calls(image, footer, 0x1a0, false)?;
    let [_, _, _, modal_new, setter, modal_child, ..] = calls.as_slice() else {
        return Err("Download Apps modal calls missing".to_owned());
    };
    let new = signature(image, "Modal::new", "55 56 57 48 81 EC D0 02 00 00 48 8D AC 24 80 00 00 00 48 C7 85 48 02 00 00 FE FF FF FF 48 89 D7 48 89 CE 48 8B 42 10")?;
    if new != *modal_new {
        return Err("Modal::new does not match the Download Apps modal".to_owned());
    }
    let child = image.read(*modal_child, 0x80).ok_or("Modal::child outside image")?;
    let modal_size = child
        .windows(5)
        .find(|w| w[0] == 0xB9 && w[3..] == [0, 0])
        .map(|w| u16::from_le_bytes([w[1], w[2]]) as usize)
        .ok_or("Modal size missing")?;

    // The on_close setter stores the Rc and its vtable as a pair; the vtable's
    // call jumps to code that reads the close slot from the app API table.
    let mut lea = 0;
    let mut stores = Vec::new();
    for ins in code(image, *setter, 0x200)? {
        if ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == Register::RAX && ins.memory_base() == Register::RIP {
            lea = ins.memory_displacement64() as usize;
        } else if ins.mnemonic() == Mnemonic::Mov && ins.op0_kind() == OpKind::Memory && ins.op1_register() == Register::RAX
            && ins.memory_base() != Register::RSP && ins.memory_base() != Register::RBP
        {
            stores.push((ins.memory_displacement64() as usize, lea));
        }
    }
    let (on_close, vtable) = stores
        .iter()
        .find_map(|&(at, _)| stores.iter().find(|&&(next, _)| next == at + 8).map(|&(_, vtable)| (at, vtable)))
        .ok_or("Modal on_close field missing")?;
    let call = image.read(vtable + 0x20, 8).map(|bytes| usize::from_le_bytes(bytes.try_into().unwrap())).ok_or("on_close vtable outside image")?;
    let jump = image.read(call, 8).filter(|bytes| bytes[..4] == [0x4C, 0x89, 0xC2, 0xE9]).ok_or("on_close shim changed")?;
    let close_fn = (call + 8).wrapping_add(i32::from_le_bytes(jump[4..8].try_into().unwrap()) as usize);
    let close_code = code(image, close_fn, 0x200)?;
    let getter = close_code
        .iter()
        .position(|ins| direct_calls(image, ins.ip() as usize, ins.len(), false).is_ok_and(|calls| calls == [api]))
        .ok_or("close getter missing")?;
    let close = close_code[getter..]
        .iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::RAX && ins.memory_base() == Register::RAX)
        .ok_or("close slot missing")?
        .memory_displacement64() as usize;

    // Every view modal wrapper loads the open slot right before the type name.
    let site = anchor(image, b"discord_desktop_user_settings::nav::download_apps::DownloadAppsModaldiscord_desk")?;
    let before = image.read(site - 0x50, 0x50).ok_or("view slot outside image")?;
    let open = before
        .windows(12)
        .find(|w| w[..4] == [0x48, 0x85, 0xC0, 0x74] && w[5..8] == [0x48, 0x8B, 0x98])
        .map(|w| u32::from_le_bytes(w[8..12].try_into().unwrap()) as usize)
        .ok_or("view slot missing")?;

    let views = Views {
        open,
        close,
        upgrade: signature(image, "upgrade", "55 41 57 41 56 41 54 56 57 53 48 83 EC 40 48 8D 6C 24 40 48 C7 45 F8 FE FF FF FF 48 89 CE 4C 8B 72 08")?,
        modal_new: new,
        modal_child: *modal_child,
        modal_any: signature(image, "Modal into AnyElement", "56 48 81 EC 30 06 00 00 48 89 CE 48 8D 8C 24 B0 02 00 00")?,
        modal_size,
        on_close,
    };
    if views.modal_size > size_of::<ModalBuffer>() || views.on_close + 0x10 > views.modal_size || open > 0x4000 || close > 0x4000 {
        return Err("view modal layout changed".to_owned());
    }
    Ok(views)
}

fn code(image: &Image, start: usize, len: usize) -> Result<Vec<Instruction>, String> {
    let bytes = image.read(start, len).ok_or("modal code outside image")?;
    Ok(Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE).into_iter().collect())
}

pub fn prepare_modals(image: &Image, settings_section: usize) -> Result<(), String> {
    // The settings section reads its user view entity, clones the view's
    // workspace handle and updates that view through update_entity.
    let section = code(image, settings_section, 0x1000)?;
    let calls: Vec<(usize, usize)> = section.iter().enumerate()
        .filter(|(_, ins)| ins.mnemonic() == Mnemonic::Call && ins.op0_kind() == OpKind::NearBranch64)
        .map(|(at, ins)| (at, ins.near_branch_target() as usize))
        .collect();
    let settings = calls.iter().find_map(|&(_, target)| {
        let bytes = image.read(target, 0x60)?;
        let add = bytes.windows(7).position(|w| w.starts_with(&[0x48, 0x81, 0xC2]))?;
        let offset = &bytes[add + 3..add + 7];
        bytes.windows(8).any(|w| w.starts_with(&[0x41, 0x83, 0xBE]) && &w[3..7] == offset && w[7] == 0)
            .then(|| u32::from_le_bytes(offset.try_into().unwrap()) as usize)
    }).ok_or("settings user view field missing")?;
    let (read, workspace) = calls.windows(2).find_map(|pair| {
        let bytes = image.read(pair[1].1, 8)?;
        (bytes[..3] == [0x48, 0x81, 0xC2] && bytes[7] == 0xE9)
            .then(|| (pair[0].1, u32::from_le_bytes(bytes[3..7].try_into().unwrap()) as usize))
    }).ok_or("settings workspace handle missing")?;
    let updates: Vec<usize> = calls.iter()
        .filter(|&&(at, _)| section[at.saturating_sub(3)..at].windows(2).any(|pair| pair[0].mnemonic() == Mnemonic::Push
            && pair[1].mnemonic() == Mnemonic::Pop && pair[1].op0_register() == Register::R9))
        .map(|&(_, target)| target)
        .collect();
    let update = match updates.as_slice() {
        [first, rest @ ..] if rest.iter().all(|other| other == first) => *first,
        _ => return Err("settings update_entity not unique".to_owned()),
    };

    // Reset Voice and Video Settings builds a confirm body, then hands it to
    // the app API's confirm modal slot from its wrapper.
    let reset = anchor(image, b"RESET_VOICE_AND_VIDEO_SETTINGS")?;
    let (builder, api, confirm, body) = direct_calls(image, reset, 0x100, false)?.into_iter().find_map(|opener| {
        let calls = direct_calls(image, opener, 0x80, false).ok()?;
        let [builder, wrapper, ..] = calls.as_slice() else { return None };
        let wrapper_code = code(image, *wrapper, 0x80).ok()?;
        let at = wrapper_code.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
        let api = direct_calls(image, wrapper_code[at].ip() as usize, 5, false).ok()?.pop()?;
        let rest = &wrapper_code[at + 1..];
        let confirm = rest.iter().find(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Memory
            && ins.memory_base() == Register::RAX)?.memory_displacement64() as usize;
        let body = rest.windows(2).find(|pair| pair[0].mnemonic() == Mnemonic::Push && pair[1].mnemonic() == Mnemonic::Pop
            && pair[1].op0_register() == Register::RCX)?[0].immediate8to64() as usize;
        Some((*builder, api, confirm, body))
    }).ok_or("confirm modal API missing")?;
    let builder_code = code(image, builder, 0x100)?;
    let at = builder_code.iter().position(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op0_kind() == OpKind::Memory
        && ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == 2).ok_or("confirm body variant missing")?;
    let variant = builder_code[at].memory_displacement64() as usize;
    // The cancel label is the last SharedString field before the variant byte.
    let cancel = builder_code[..at].iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Movups && ins.op0_kind() == OpKind::Memory && (ins.memory_displacement64() as usize) < variant)
        .map(|ins| ins.memory_displacement64() as usize)
        .max().ok_or("confirm body cancel missing")?;
    if cancel + size_of::<SharedString>() > variant || variant >= body || body > 0x100 || confirm > 0x4000 {
        return Err("confirm modal layout changed".to_owned());
    }
    match prepare_views(image, api) {
        Ok(views) => {
            let _ = VIEWS.set(views);
        }
        Err(err) => crate::log(&format!("settings: view modals unavailable: {err}")),
    }
    MODALS.set(Modals { settings, read, workspace, update, api, confirm, builder, cancel, variant })
        .map_err(|_| "modals already prepared".to_owned())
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
            self.callback(button.0.as_mut_ptr().add(builders.button_click), [content as usize, name.as_ptr() as usize, name.len()], &VIEW_CALLBACK);
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        Some(out)
    }

    pub fn info_button(&self, mut parent: Div, id: &'static str, name: &'static str, content: fn(&'static str) -> (&'static str, &'static str)) -> Option<Div> {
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
            self.callback(button.0.as_mut_ptr().add(builders.button_click), [content as usize, name.as_ptr() as usize, name.len()], &INFO_CALLBACK);
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        Some(out)
    }
}
