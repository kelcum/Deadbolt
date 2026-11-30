use core::ffi::c_void;
use core::mem::transmute;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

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

static MODALS: OnceLock<Modals> = OnceLock::new();
static WORKSPACE: AtomicU64 = AtomicU64::new(0);

static INFO_CALLBACK: CallbackVtable = CallbackVtable::new(on_info as *const c_void);
static CLOSE_CALLBACK: CallbackVtable = CallbackVtable::new(on_close as *const c_void);
static OPEN_CALLBACK: CallbackVtable = CallbackVtable::new(on_workspace as *const c_void);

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
        WORKSPACE.store(read(entity, app).add(modals.workspace).cast::<u64>().read_unaligned(), Ordering::Relaxed);
    }
}

impl Gpui {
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
