mod locate;
mod modal;
mod widgets;

use core::ffi::c_void;
use core::mem::transmute;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::components::artwork;
use crate::utils::image::{choose, Image, Survivors};
use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};
use locate::direct_calls;
pub use locate::{abi, anchor, asset_loader, call_target, install, readiness, sidebar, SharedString, Sidebar};
use locate::{Basics, Builders, RasterArg, Style, BASICS, PREPARED};
#[cfg(windows)]
pub use modal::{close_panel, open_panel, redraw_all, redraw_view, set_panel, ViewRefusal};
pub use modal::{prepare_modals, remember_workspace, Ask, ModalSize};
pub use widgets::Choice;

#[repr(C, align(16))]
pub struct Div([u8; 0x88]);
pub type Action = (&'static str, &'static str, f32, fn());

#[repr(C, align(16))]
struct Switch([u8; 0x258]);

#[repr(C, align(16))]
struct Button([u8; 0x400]);

#[repr(C, align(16))]
struct Svg([u8; 0x600]);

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
    call_once: *const c_void,
    call_mut: *const c_void,
    call: *const c_void,
}

// SAFETY: the vtable contains only immutable function pointers and layout data.
unsafe impl Sync for CallbackVtable {}

impl CallbackVtable {
    const fn new(call: *const c_void) -> Self {
        Self {
            drop: 0,
            size: size_of::<[usize; 3]>(),
            align: align_of::<usize>(),
            call_once: call,
            call_mut: call,
            call,
        }
    }
}

#[repr(u8)]
pub enum Variant {
    Primary = 0,
    Secondary = 1,
    Danger = 2,
    DangerSecondary = 3,
    Positive = 4,
    #[cfg_attr(not(windows), allow(dead_code))]
    IconOnly = 8,
}

#[repr(u8)]
pub enum Size {
    Sm = 1,
    Md = 2,
}

#[repr(u8)]
pub enum AlignItems {
    Center = 4,
    Stretch = 6,
}

#[repr(u8)]
pub enum Align {
    Start = 0,
    FlexEnd = 3,
    Center = 4,
    SpaceBetween = 6,
    SpaceEvenly = 7,
}

#[derive(Clone, Copy)]
pub enum Ink {
    Light,
    Dark,
}

#[derive(Clone, Copy)]
pub enum Access {
    Enabled,
    Disabled,
}

#[repr(C)]
struct StrAction {
    call: usize,
    arg: *const u8,
    len: usize,
}

impl StrAction {
    fn words(call: usize, arg: &'static str) -> [usize; 3] {
        [call, arg.as_ptr() as usize, arg.len()]
    }

    /// # Safety
    ///
    /// These words were written by `words`, which takes them from a `&'static str`.
    unsafe fn arg(&self) -> &'static str {
        std::str::from_utf8_unchecked(std::slice::from_raw_parts(self.arg, self.len))
    }
}

static SWITCH_CALLBACK: CallbackVtable = CallbackVtable::new(on_switch as *const c_void);
static BUTTON_CALLBACK: CallbackVtable = CallbackVtable::new(on_button as *const c_void);
static BUTTON_FOR_CALLBACK: CallbackVtable = CallbackVtable::new(on_button_for as *const c_void);

unsafe extern "C" fn on_switch(action: *const StrAction, checked: bool, _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: our GPUI closure captures a change handler and the id it is called with, written by StrAction::words.
    let (change, id) = unsafe {
        (
            transmute::<usize, fn(&'static str, bool)>((*action).call),
            (*action).arg(),
        )
    };
    change(id, checked);
}

unsafe extern "C" fn on_button(action: *const usize, _event: *const c_void, _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: our GPUI closure captures one function pointer of this type.
    let click: fn() = unsafe { transmute(*action) };
    click();
}

unsafe extern "C" fn on_button_for(
    action: *const StrAction,
    _event: *const c_void,
    _window: *mut c_void,
    app: *mut c_void,
) {
    // SAFETY: our GPUI closure captures a click handler and the arg it is called with, written by StrAction::words.
    let (click, arg) = unsafe { (transmute::<usize, fn(&'static str)>((*action).call), (*action).arg()) };
    scoped(&[(&CLICK_APP, app as usize)], || click(arg));
}

struct Controls {
    builders: Builders,
    switch_label: usize,
    switch_description: usize,
    button_scale: usize,
    button_wide: Option<usize>,
}

static CONTROLS: OnceLock<Controls> = OnceLock::new();
// StyleRefinement::default and the Interactivity hover_style, hitbox behaviour and
// scroll_offset offsets. See docs/re/hover.md and docs/re/select.md.
static HOVER: OnceLock<Hover> = OnceLock::new();
// Deferred's into_any and the Div's Interactivity box offset. See docs/re/select.md.
static OVERLAY: OnceLock<Overlay> = OnceLock::new();
// Interactivity mouse_down_listeners and element_id offsets, the Window rendered view stack
// (ptr, len) offsets and App::notify. See docs/re/select.md.
static DISMISS: OnceLock<(usize, usize, [usize; 2], usize)> = OnceLock::new();
const STYLE_REFINEMENT_SIZE: usize = 0x280;
// App's clipboard read, ClipboardItem::text and the drops of the item and the text.
static CLIPBOARD: OnceLock<Clipboard> = OnceLock::new();
// Mana Button icon (Option<IconName> u16) and disabled offsets, Switch disabled offset,
// and every IconName path with its id.
static BUTTON_FIELDS: OnceLock<ButtonFields> = OnceLock::new();
static SWITCH_DISABLED: OnceLock<usize> = OnceLock::new();
// Mana Button tooltip text (Option<SharedString>) and position (Option<u8>) offsets.
static TOOLTIP_FIELDS: OnceLock<(usize, usize)> = OnceLock::new();
struct Hover {
    default: usize,
    style: usize,
    behaviour: usize,
    scroll: Option<usize>,
}
struct Overlay {
    into_any: usize,
    interactivity: usize,
}
struct Clipboard {
    read: usize,
    text: usize,
    item_drops: [usize; 2],
    text_drops: [usize; 2],
}
struct ButtonFields {
    icon: usize,
    disabled: usize,
}
static ICONS: OnceLock<Vec<(String, u16)>> = OnceLock::new();
static CLICK_APP: AtomicUsize = AtomicUsize::new(0);
static IMAGE_APP: AtomicUsize = AtomicUsize::new(0);
static IMAGE_SKIP_LOGGED: crate::LogOnce = crate::LogOnce::new();

pub use modal::with_window;

pub fn render_with_app<R>(app: *mut c_void, render: impl FnOnce() -> R) -> R {
    scoped(&[(&IMAGE_APP, app as usize)], render)
}

fn scoped<R>(values: &[(&AtomicUsize, usize)], run: impl FnOnce() -> R) -> R {
    struct Clear<'a>(&'a [(&'a AtomicUsize, usize)]);
    impl Drop for Clear<'_> {
        fn drop(&mut self) {
            for (cell, _) in self.0 {
                cell.store(0, Ordering::Relaxed);
            }
        }
    }
    for (cell, value) in values {
        cell.store(*value, Ordering::Relaxed);
    }
    let _clear = Clear(values);
    run()
}

pub fn read_clipboard(app: *mut c_void) -> Option<String> {
    let clipboard = CLIPBOARD.get()?;
    let (mut item, mut string) = ([0usize; 3], [0usize; 3]);
    // SAFETY: the calls Phoenix's text input pastes with. Both write an Option whose
    // None is a first word of usize::MAX. Phoenix's own drops free the item and text,
    // since only Phoenix's allocator can.
    unsafe {
        let read: extern "C" fn(*mut [usize; 3], usize) = transmute(clipboard.read);
        read(&mut item, app as usize);
        if item[0] == usize::MAX {
            return None;
        }
        let text: extern "C" fn(*mut [usize; 3], *const [usize; 3]) = transmute(clipboard.text);
        text(&mut string, &item);
        let pasted = (string[0] != usize::MAX).then(|| {
            let pasted =
                String::from_utf8_lossy(std::slice::from_raw_parts(string[1] as *const u8, string[2])).into_owned();
            for drop in clipboard.text_drops {
                transmute::<usize, extern "C" fn(*mut [usize; 3])>(drop)(&mut string);
            }
            pasted
        });
        for drop in clipboard.item_drops {
            transmute::<usize, extern "C" fn(*mut [usize; 3])>(drop)(&mut item);
        }
        pasted
    }
}

// Native text borrows its string for as long as Phoenix keeps the element.
pub fn intern(text: String) -> &'static str {
    static TEXTS: std::sync::Mutex<Option<std::collections::HashSet<&'static str>>> = std::sync::Mutex::new(None);
    let mut texts = crate::utils::sync::lock(&TEXTS);
    let texts = texts.get_or_insert_default();
    match texts.get(text.as_str()) {
        Some(text) => text,
        None => {
            let text: &'static str = Box::leak(text.into_boxed_str());
            texts.insert(text);
            text
        }
    }
}

fn prepare_clipboard(image: &Image) -> Result<Clipboard, String> {
    let calls = |function: usize| -> Vec<usize> {
        image.function_bounds(function).map_or_else(Vec::new, |(start, end)| {
            direct_calls(image, start, end - start, false).unwrap_or_default()
        })
    };
    let follow = |mut ip: usize, count: usize| -> Option<Vec<usize>> {
        let mut found = Vec::new();
        for _ in 0..64 {
            if found.len() == count {
                return Some(found);
            }
            let ins = image.decoder(ip, 16)?.decode();
            ip = match ins.mnemonic() {
                Mnemonic::Jmp if ins.op0_kind() == OpKind::NearBranch64 => ins.near_branch_target() as usize,
                Mnemonic::Jmp | Mnemonic::Ret | Mnemonic::Ud2 => return None,
                Mnemonic::Call => {
                    found.push(*direct_calls(image, ip, ins.len(), false).ok()?.first()?);
                    ins.next_ip() as usize
                }
                _ => ins.next_ip() as usize,
            };
        }
        None
    };
    let decode = |function: usize| -> Vec<Instruction> {
        image
            .function_bounds(function)
            .and_then(|(start, end)| image.instructions(start, end - start))
            .unwrap_or_default()
    };
    let glue = |mut ip: usize| -> Option<[usize; 2]> {
        let mut drop = None;
        for _ in 0..16 {
            let ins = image.decoder(ip, 16)?.decode();
            match ins.mnemonic() {
                Mnemonic::Call if drop.is_none() => {
                    drop = Some(*direct_calls(image, ip, ins.len(), false).ok()?.first()?)
                }
                Mnemonic::Jmp => return Some([drop?, locate::branch_target(image, &ins)?]),
                Mnemonic::Call | Mnemonic::Ret | Mnemonic::Ud2 => return None,
                _ if ins.op0_kind() == OpKind::NearBranch64 => return None,
                _ => {}
            }
            ip = ins.next_ip() as usize;
        }
        None
    };
    let is_none = |ins: &Instruction, store: bool| {
        ins.memory_size() == MemorySize::UInt64
            && matches!(ins.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64)
            && ins.immediate(1) == u64::MAX
            && ins.mnemonic() == if store { Mnemonic::Mov } else { Mnemonic::Cmp }
    };
    let text_drops = |text: usize| -> Option<[usize; 2]> {
        let stores: Vec<usize> = decode(text)
            .iter()
            .filter(|ins| ins.op0_kind() == OpKind::Memory && is_none(ins, true))
            .map(|ins| ins.next_ip() as usize)
            .collect();
        let [after] = stores[..] else { return None };
        follow(after, 2)?.try_into().ok()
    };
    let from_paste_error = image
        .string_refs(b"the clipboard holds no text")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .flat_map(|function| {
            let code: Vec<Instruction> = decode(function)
                .into_iter()
                .filter(|ins| ins.mnemonic() != Mnemonic::Nop)
                .collect();
            code.windows(3)
                .filter_map(|window| {
                    let [read, none, je] = window else { return None };
                    if read.mnemonic() != Mnemonic::Call || !is_none(none, false) || je.mnemonic() != Mnemonic::Je {
                        return None;
                    }
                    let read = *direct_calls(image, read.ip() as usize, read.len(), false)
                        .ok()?
                        .first()?;
                    let [text, item] = follow(je.next_ip() as usize, 2)?[..] else {
                        return None;
                    };
                    Some((read, text, glue(item)?, text_drops(text)?))
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let found: Vec<(usize, usize, [usize; 2], [usize; 2])> = image
        .find(b"failed to read the clipboard for paste: ")
        .into_iter()
        // The format template starts with the piece's length byte.
        .flat_map(|at| image.lea_refs(at - 1))
        .filter_map(|site| image.function_start(site))
        .flat_map(|poll| image.pointer_refs(poll))
        // The future's vtable: drop, size and align, then poll.
        .flat_map(|slot| image.lea_refs(slot - 0x18))
        .filter_map(|site| {
            let spawner = calls(image.function_start(site)?);
            let paste = *spawner.get(1)?;
            let (start, end) = image.function_bounds(paste)?;
            // After ClipboardItem::text, no text drops the item and empty text drops the text, then the item.
            let mut branches = image
                .decoder(start, end - start)?
                .into_iter()
                .skip_while(|ins| ins.mnemonic() != Mnemonic::Call)
                .filter(|ins| ins.mnemonic() == Mnemonic::Je)
                .map(|ins| ins.near_branch_target() as usize);
            let (item, both) = (follow(branches.next()?, 2)?, follow(branches.next()?, 4)?);
            (both[2..] == item[..]).then_some((
                *spawner.first()?,
                *calls(paste).first()?,
                [item[0], item[1]],
                [both[0], both[1]],
            ))
        })
        .chain(from_paste_error)
        .collect();
    let (read, text, item_drops, text_drops) = crate::utils::image::unique(found, "clipboard read")?;
    Ok(Clipboard {
        read,
        text,
        item_drops,
        text_drops,
    })
}

fn prepare_hover(image: &Image, text_block: usize) -> Result<Hover, String> {
    let (_, args) = locate::abi(image);
    let calls = |function: usize| -> Vec<usize> {
        image.function_bounds(function).map_or_else(Vec::new, |(start, end)| {
            direct_calls(image, start, end - start, false)
                .unwrap_or_default()
                .into_iter()
                .filter(|target| !(start..end).contains(target))
                .collect()
        })
    };
    // The text element starts from StyleRefinement::default and copies it into itself.
    let defaults: Vec<usize> = calls(text_block)
        .into_iter()
        .filter_map(|element| {
            let default = *calls(element).first()?;
            let (start, end) = image.function_bounds(element)?;
            image
                .decoder(start, end - start)?
                .into_iter()
                .any(|ins| locate::mov_imm32(&ins, args[2]) == Some(STYLE_REFINEMENT_SIZE))
                .then_some(default)
        })
        .collect();
    let [default] = defaults[..] else {
        return Err(format!(
            "StyleRefinement::default not unique ({} matches)",
            defaults.len()
        ));
    };
    // should_insert_hitbox is three calls under Interactivity::prepaint.
    let mut reached: Vec<usize> = image
        .functions_at_column(b"div.rs", 59)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    for _ in 0..3 {
        reached = reached.into_iter().flat_map(calls).collect();
        reached.sort_unstable();
        reached.dedup();
    }
    let offsets: Vec<(usize, usize, Option<usize>)> = reached
        .into_iter()
        .filter_map(|function| {
            let code: Vec<Instruction> = image
                .decoder(function, 0x100)?
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                .collect();
            // It first checks hitbox_behavior != Normal.
            let behaviour = code.first().filter(|ins| {
                ins.mnemonic() == Mnemonic::Cmp
                    && ins.memory_size() == MemorySize::UInt8
                    && ins.op1_kind() == OpKind::Immediate8
                    && ins.immediate8() == 0
            })?;
            // scroll_offset.is_some() comes right before tracked_focus_handle.is_some().
            let scroll = code.windows(3).find_map(|window| {
                let [scroll, jne, focus] = window else { return None };
                (scroll.mnemonic() == Mnemonic::Cmp
                    && scroll.memory_size() == MemorySize::UInt64
                    && scroll.op1_kind() == OpKind::Immediate8to64
                    && scroll.immediate8to64() == 0
                    && jne.mnemonic() == Mnemonic::Jne
                    && focus.mnemonic() == Mnemonic::Cmp
                    && focus.memory_size() == MemorySize::UInt8
                    && focus.op1_kind() == OpKind::Immediate8
                    && focus.immediate8() == 2)
                    .then(|| scroll.memory_displacement64() as usize)
            });
            code.windows(3).find_map(|window| {
                let [hover, jne, group] = window else { return None };
                (hover.mnemonic() == Mnemonic::Cmp
                    && hover.memory_size() == MemorySize::UInt64
                    && hover.op1_kind() == OpKind::Immediate8to64
                    && hover.immediate8to64() == 0
                    && jne.mnemonic() == Mnemonic::Jne
                    && group.mnemonic() == Mnemonic::Cmp
                    && group.memory_size() == MemorySize::UInt8
                    && group.op1_kind() == OpKind::Immediate8
                    && group.immediate8() == 0xff)
                    .then(|| {
                        (
                            hover.memory_displacement64() as usize,
                            behaviour.memory_displacement64() as usize,
                            scroll,
                        )
                    })
            })
        })
        .collect();
    let [(offset, behaviour, scroll)] = offsets[..] else {
        return Err(format!("should_insert_hitbox not unique ({} matches)", offsets.len()));
    };
    if offset + 8 > size_of::<Svg>() {
        return Err("hover style outside the svg".to_owned());
    }
    Ok(Hover {
        default,
        style: offset,
        behaviour,
        scroll,
    })
}

fn prepare_overlay(image: &Image, style_mut: usize) -> Result<Overlay, String> {
    // Phoenix calls deferred() out of line once and boxes the result right after.
    let sites: Vec<usize> = image
        .locations_at_column(b"elements/deferred.rs", 27)
        .into_iter()
        .flat_map(|location| image.lea_refs(location))
        .filter_map(|site| image.function_start(site))
        .flat_map(|deferred| image.callers(deferred))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("deferred() caller not unique ({} matches)", sites.len()));
    };
    let into_any = image
        .decoder(site, 0x40)
        .ok_or("deferred() caller outside image")?
        .into_iter()
        .skip(1)
        .find_map(|ins| locate::call_target(image, &ins))
        .ok_or("Deferred into_any missing")?;
    let loads: Vec<usize> = image
        .decoder(style_mut, 0x40)
        .ok_or("Div style accessor outside image")?
        .into_iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
        .filter(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Memory)
        .map(|ins| ins.memory_displacement64() as usize)
        .collect();
    match loads[..] {
        [.., interactivity, _] if interactivity + 8 <= size_of::<Div>() => Ok(Overlay {
            into_any,
            interactivity,
        }),
        _ => Err("Div style accessor changed".to_owned()),
    }
}

fn entity_id_halves(code: &[Instruction], args: [Register; 4], args32: [Register; 4]) -> Result<(), String> {
    let at = code.first().map_or(0, |ins| ins.ip());
    let (mut halves, mut held) = ([false; 2], [true; 3]);
    for ins in code.iter().take_while(|ins| ins.mnemonic() != Mnemonic::Call) {
        let writes_only = matches!(
            ins.mnemonic(),
            Mnemonic::Mov | Mnemonic::Lea | Mnemonic::Movzx | Mnemonic::Movsx | Mnemonic::Movsxd | Mnemonic::Pop
        );
        let registers = (0..ins.op_count())
            .filter(|&operand| ins.op_kind(operand) == OpKind::Register && (operand > 0 || !writes_only))
            .map(|operand| ins.op_register(operand));
        let addresses = [ins.memory_base(), ins.memory_index()]
            .into_iter()
            .filter(|_| (0..ins.op_count()).any(|operand| ins.op_kind(operand) == OpKind::Memory));
        for register in registers.chain(addresses) {
            let Some(i) = (1..=3).find(|&i| held[i - 1] && register.full_register() == args[i]) else {
                continue;
            };
            match i {
                3 => return Err(format!("{at:#x} reads a fourth argument")),
                _ if register == args32[i] => halves[i - 1] = true,
                _ => return Err(format!("{at:#x} reads a whole id argument")),
            }
        }
        if ins.op0_kind() == OpKind::Register {
            if let Some(i) = (1..=3).find(|&i| ins.op0_register().full_register() == args[i]) {
                held[i - 1] = false;
            }
        }
    }
    if halves != [true; 2] {
        return Err(format!("{at:#x} does not read both id halves before its first call"));
    }
    Ok(())
}

fn prepare_dismiss(image: &Image, into_any: usize) -> Result<(usize, usize, [usize; 2], usize), String> {
    let (args, args32) = locate::abi(image);
    let functions = |what: &str, file: &[u8], col: u32| -> Result<Vec<usize>, String> {
        let file_name = String::from_utf8_lossy(file);
        let locations = image.locations_at_column(file, col);
        if locations.is_empty() {
            return Err(format!("{what}: no {file_name} column {col} location"));
        }
        let mut functions: Vec<usize> = locations
            .into_iter()
            .flat_map(|location| image.lea_refs(location))
            .filter_map(|site| image.function_start(site))
            .collect();
        functions.sort_unstable();
        functions.dedup();
        if functions.is_empty() {
            return Err(format!(
                "{what}: no function references a {file_name} column {col} location"
            ));
        }
        Ok(functions)
    };
    let body = |function: usize| -> Vec<Instruction> {
        image
            .function_bounds(function)
            .and_then(|(start, end)| image.read(start, end - start))
            .map(|code| {
                Decoder::with_ip(64, code, function as u64, DecoderOptions::NONE)
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default()
    };
    // WindowInvalidator::invalidate_view's borrow, inlined into App::notify.
    let notify = choose(
        functions("App::notify", b"src/window.rs", 36)?,
        Survivors::One,
        |function| entity_id_halves(&body(function), args, args32).map(|()| function),
    )
    .named("App::notify")?;
    // Window::current_view reads the rendered view stack's len, then its ptr.
    let views: Vec<[usize; 2]> = functions("Window::current_view", b"src/window.rs", 52)?
        .into_iter()
        .filter_map(|function| {
            let loads: Vec<usize> = body(function)
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                .filter(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.op1_kind() == OpKind::Memory
                        && ins.memory_base() == args[0]
                        && ins.memory_index() == Register::None
                })
                .map(|ins| ins.memory_displacement64() as usize)
                .collect();
            match loads[..] {
                [len, ptr] if ptr + 8 == len => Some([ptr, len]),
                _ => None,
            }
        })
        .collect();
    let views = crate::utils::image::unique(views, "Window::current_view")?;
    // Interactivity::paint drains mouse_down_listeners first: lea of the Vec, then its len.
    let paints = functions("Interactivity::paint", b"elements/div.rs", 35)?;
    let [paint] = paints[..] else {
        return Err(format!("Interactivity::paint not unique ({} functions)", paints.len()));
    };
    let mouse_down = body(paint)
        .windows(2)
        .find_map(|window| {
            let [vec, len] = window else { return None };
            (vec.mnemonic() == Mnemonic::Lea
                && !matches!(vec.memory_base(), Register::RSP | Register::RBP | Register::RIP)
                && len.mnemonic() == Mnemonic::Mov
                && len.op1_kind() == OpKind::Memory
                && len.memory_base() == vec.memory_base()
                && len.memory_displacement64() == vec.memory_displacement64() + 0x10)
                .then(|| vec.memory_displacement64() as usize)
        })
        .ok_or("mouse_down_listeners missing")?;
    // Drawable<Div>::request_layout first checks the Div's element_id for None.
    let code = image.code().ok_or("code section missing")?;
    let element_id = body(into_any)
        .into_iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand())
        .filter_map(|ins| {
            let vtable = ins.ip_rel_memory_address() as usize;
            let mut layout = image
                .read_usize(vtable + 0x20)
                .filter(|_| image.read_usize(vtable + 0x10) == Some(8))?;
            if !(code.base..code.base + code.size).contains(&layout) {
                return None;
            }
            let thunk = image.decoder(layout, 0x10)?.decode();
            if thunk.mnemonic() == Mnemonic::Jmp {
                layout = locate::branch_target(image, &thunk)?;
            }
            image
                .decoder(layout, 0x100)?
                .into_iter()
                .find(|ins| {
                    ins.mnemonic() == Mnemonic::Cmp
                        && ins.memory_size() == MemorySize::UInt8
                        && ins.op1_kind() == OpKind::Immediate8
                        && ins.immediate8() == 0xff
                        && !matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP)
                })
                .map(|ins| ins.memory_displacement64() as usize)
        })
        .next()
        .ok_or("Div element_id missing")?;
    Ok((mouse_down, element_id, views, notify))
}

fn prepare_button_fields(image: &Image, button_size: usize) -> Result<ButtonFields, String> {
    let stack = |ins: &Instruction| matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP);
    // icon_button(id, IconName, label) right after a translated label: the sessions page's
    // log out button, and the Clear button (its English label sits right before its key).
    // A build can inline either one, so each that still calls it must agree on the field.
    let icon_field = |icon_button: usize| {
        let code = image.instructions(icon_button, 0x90)?;
        let at = code.iter().position(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_size() == MemorySize::UInt16
                && ins.op1_kind() == OpKind::Register
                && !stack(ins)
        })?;
        let icon = &code[at];
        let field = icon.memory_displacement64();
        let some = code[at + 1..].iter().take(3).any(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_size() == MemorySize::UInt8
                && ins.memory_base() == icon.memory_base()
                && ins.memory_displacement64() == field + 2
                && ins.try_immediate(1).ok() == Some(1)
        });
        some.then_some(field as usize)
    };
    let mut icons: Vec<usize> = [&b"AUTH_SESSIONS_SESSION_LOG_OUT"[..], b"ClearCLEAR"]
        .into_iter()
        .flat_map(|key| image.string_refs(key))
        .filter_map(|site| match direct_calls(image, site, 0x80, false).ok()?[..] {
            [_, icon_button, ..] => icon_field(icon_button),
            _ => None,
        })
        .collect();
    icons.sort_unstable();
    icons.dedup();
    let [icon] = icons[..] else {
        return Err(format!("icon button icon field not unique ({icons:x?})"));
    };
    // The payment flow's subscribe button is disabled by the flag that also gives it its tooltip.
    let site = anchor(image, b"DESKTOP_DEVTOOLS_PAYMENT_FLOW_ALREADY_SUBSCRIBED")?;
    let start = image.function_start(site).ok_or("payment flow outside a function")?;
    let code = image
        .instructions(start, site - start)
        .ok_or("payment flow outside image")?;
    let test = code
        .windows(2)
        .rposition(|pair| {
            pair[0].mnemonic() == Mnemonic::Test
                && pair[0].op0_kind() == OpKind::Register
                && pair[0].op1_kind() == OpKind::Register
                && pair[0].op0_register() == pair[0].op1_register()
                && pair[1].mnemonic() == Mnemonic::Je
        })
        .ok_or("subscribed flag test missing")?;
    let flag = code[test].op0_register().full_register();
    // Linux stores the register the flag was copied from.
    let copied = code[..test]
        .iter()
        .rfind(|ins| ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == flag)
        .filter(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Register)
        .map(|ins| ins.op1_register().full_register());
    let disabled = code[..test]
        .iter()
        .rfind(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_size() == MemorySize::UInt8
                && ins.op1_kind() == OpKind::Register
                && (ins.op1_register().full_register() == flag || Some(ins.op1_register().full_register()) == copied)
                && !stack(ins)
        })
        .ok_or("button disabled field missing")?
        .memory_displacement64() as usize;
    if icon + 2 > button_size || disabled >= button_size {
        return Err("button icon or disabled field outside the button".to_owned());
    }
    Ok(ButtonFields { icon, disabled })
}

// Discord gives the devtools "Already subscribed" button a tooltip with tooltip_text then tooltip,
// whose stores give the field offsets.
fn prepare_tooltip_fields(image: &Image, button_size: usize) -> Result<(usize, usize), String> {
    let (args, _) = locate::abi(image);
    let site = anchor(image, b"DESKTOP_DEVTOOLS_PAYMENT_FLOW_ALREADY_SUBSCRIBED")?;
    let [_, text, position, ..] = direct_calls(image, site, 0x70, false)?[..] else {
        return Err("tooltip setters missing".to_owned());
    };
    let text = image
        .instructions(text, 0x40)
        .ok_or("tooltip text setter outside image")?
        .iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Lea && ins.memory_base() == args[1])
        .ok_or("tooltip text field missing")?
        .memory_displacement64() as usize;
    let position = image
        .instructions(position, 0x60)
        .ok_or("tooltip setter outside image")?
        .iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
                && ins.op1_kind() == OpKind::Immediate8
                && ins.immediate8() == 0
        })
        .ok_or("tooltip position field missing")?
        .memory_displacement64() as usize;
    if text + size_of::<SharedString>() > button_size || position >= button_size {
        return Err("tooltip fields outside the button".to_owned());
    }
    Ok((text, position))
}

// Switch::new clears the two flags after the checked byte with one word store; disabled is the first.
fn prepare_switch_disabled(image: &Image, switch_new: usize, switch_size: usize) -> Result<usize, String> {
    let disabled = image
        .decoder(switch_new, 0x110)
        .ok_or("switch builder outside image")?
        .into_iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
        .find(|ins| {
            ins.mnemonic() == Mnemonic::And
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_size() == MemorySize::UInt16
                && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
                && ins.op1_kind() == OpKind::Immediate8to16
                && ins.immediate8to16() == 0
        })
        .ok_or("switch disabled field missing")?
        .memory_displacement64() as usize;
    if disabled + 2 > switch_size {
        return Err("switch disabled field outside the switch".to_owned());
    }
    Ok(disabled)
}

fn keep<T>(cell: &OnceLock<T>, found: Result<T, String>, off: &str) {
    match found {
        Ok(found) => {
            let _ = cell.set(found);
        }
        Err(err) => crate::log(&format!("settings: {off}: {err}")),
    }
}

pub fn prepare(image: &Image, developer_mode: usize) -> Result<(), String> {
    let result = prepare_controls(image, developer_mode);
    let _ = PREPARED.set(match result {
        Ok(()) => locate::Readiness::Ready,
        Err(_) => locate::Readiness::Unavailable,
    });
    result
}

fn prepare_controls(image: &Image, developer_mode: usize) -> Result<(), String> {
    let basics = BASICS.get().ok_or("GPUI builders not located")?;
    let controls = controls(image, developer_mode, basics)?;
    artwork::ready(controls.builders.allocate);
    keep(
        &HOVER,
        prepare_hover(image, basics.text_block),
        "hover styles unavailable",
    );
    keep(
        &OVERLAY,
        prepare_overlay(image, basics.style_mut),
        "dropdown overlays off",
    );
    keep(
        &DISMISS,
        prepare_dismiss(image, basics.into_any),
        "dropdown outside clicks and scrolling off",
    );
    keep(&CLIPBOARD, prepare_clipboard(image), "clipboard unavailable");
    keep(
        &BUTTON_FIELDS,
        prepare_button_fields(image, controls.builders.button_size),
        "button icons and disabled buttons off",
    );
    keep(
        &TOOLTIP_FIELDS,
        prepare_tooltip_fields(image, controls.builders.button_size),
        "button tooltips unavailable",
    );
    keep(
        &SWITCH_DISABLED,
        prepare_switch_disabled(image, controls.builders.switch_new, controls.builders.switch_size),
        "disabled switches unavailable",
    );
    keep(
        &ICONS,
        locate::icon_names(image, "icons/Settings.svg"),
        "native icon names unavailable",
    );
    if let Err(err) = &controls.builders.svg {
        crate::log(&format!("settings: vector artwork off: {err}"));
    }
    if let Err(err) = &controls.builders.raster {
        crate::log(&format!("settings: images off: {err}"));
    }
    CONTROLS
        .set(controls)
        .map_err(|_| "GPUI controls already prepared".to_owned())
}

fn controls(image: &Image, developer_mode: usize, basics: &Basics) -> Result<Controls, String> {
    let builders = locate::builders(
        image,
        developer_mode,
        basics,
        size_of::<Switch>(),
        size_of::<Button>(),
        size_of::<Svg>(),
    )?;
    let switches = direct_calls(image, developer_mode, 0x202, false)?;
    let [_, _, label, _, _, description, ..] = switches.as_slice() else {
        return Err("Developer Mode switch builders missing".to_owned());
    };
    // On Linux the setter sits one call below a wrapper.
    let field = |setter: usize| -> Result<usize, String> {
        let inner = direct_calls(image, setter, 0x80, true)?;
        [setter]
            .into_iter()
            .chain(inner.first().copied())
            .find_map(|function| {
                let code: Vec<Instruction> = image
                    .decoder(function, 0x150)?
                    .into_iter()
                    .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                    .collect();
                code.windows(2).find_map(|window| {
                    let [tag, check] = window else { return None };
                    (tag.mnemonic() == Mnemonic::Movzx
                        && tag.memory_size() == MemorySize::UInt8
                        && check.mnemonic() == Mnemonic::Cmp
                        && check.op1_kind() == OpKind::Immediate8
                        && check.immediate8() == 0xff)
                        .then(|| tag.memory_displacement64() as usize)
                })
            })
            .ok_or_else(|| "GPUI setter field missing".to_owned())
    };
    let switch_label = field(*label)?;
    let switch_description = field(*description)?;
    if switch_label.max(switch_description) + size_of::<SharedString>() > builders.switch_size {
        return Err("Developer Mode switch layout changed".to_owned());
    }
    let remove = anchor(image, b"forum-reaction-remove")?;
    let button_scale = image
        .decoder(remove, 0x40)
        .ok_or("forum reaction button outside image")?
        .into_iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.memory_size() == MemorySize::UInt8
                && ins.op1_kind() == OpKind::Immediate8
                && ins.immediate8() == 1
        })
        .ok_or("forum reaction button size missing")?
        .memory_displacement64() as usize;
    if button_scale >= builders.button_size {
        return Err("forum reaction button size outside its buffer".to_owned());
    }
    // The add payment and invite auth submit buttons are full width Mana buttons.
    let mut wide: Vec<usize> = [&b"subs-add-payment"[..], b"invite-auth-submit"]
        .into_iter()
        .flat_map(|id| image.string_refs(id))
        .filter_map(|site| {
            image
                .decoder(site, 0x40)?
                .into_iter()
                .skip_while(|ins| locate::call_target(image, ins) != Some(builders.button_new))
                .find(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.memory_size() == MemorySize::UInt8
                        && ins.op1_kind() == OpKind::Immediate8
                        && ins.immediate8() == 1
                })
                .map(|ins| ins.memory_displacement64() as usize)
        })
        .filter(|&at| at < builders.button_size && at != button_scale)
        .collect();
    wide.sort_unstable();
    wide.dedup();
    let button_wide = match wide[..] {
        [at] => Some(at),
        _ => {
            crate::log(&format!("settings: full width buttons off ({} matches)", wide.len()));
            None
        }
    };
    Ok(Controls {
        builders,
        switch_label,
        switch_description,
        button_scale,
        button_wide,
    })
}

impl Div {
    const EMPTY: Div = Div([0; 0x88]);

    unsafe fn interactivity(&mut self, overlay: &Overlay) -> *mut u8 {
        // SAFETY: the caller's Div boxes its Interactivity at the located offset.
        unsafe {
            self.0
                .as_mut_ptr()
                .add(overlay.interactivity)
                .cast::<*mut u8>()
                .read_unaligned()
        }
    }
}

unsafe fn allocate<T>(align: usize, size: usize) -> *mut T {
    // SAFETY: the located allocator takes an alignment and a size, as Phoenix's own callers pass them.
    let allocate: extern "C" fn(usize, usize) -> *mut T =
        unsafe { transmute(CONTROLS.get().unwrap().builders.allocate) };
    allocate(align, size)
}

// The IconName id of a path such as "icons/Bell.svg".
#[cfg_attr(not(windows), allow(dead_code))]
pub fn icon(path: &str) -> Option<u16> {
    ICONS.get()?.iter().find(|(name, _)| name == path).map(|&(_, id)| id)
}

pub fn allocator() -> Option<usize> {
    CONTROLS.get().map(|controls| controls.builders.allocate)
}

pub struct Gpui;

impl Gpui {
    fn callback(&self, target: *mut u8, action: [usize; 3], vtable: &'static CallbackVtable) {
        // SAFETY: Phoenix allocates and later drops this Rc using its own allocator.
        unsafe {
            let rc = allocate::<Callback>(align_of::<Callback>(), size_of::<Callback>());
            rc.write(Callback {
                strong: 1,
                weak: 1,
                action,
            });
            target.cast::<*mut Callback>().write_unaligned(rc);
            target
                .add(size_of::<usize>())
                .cast::<*const CallbackVtable>()
                .write_unaligned(vtable);
        }
    }

    pub fn button(&self, parent: Div, label: &'static str, variant: Variant, click: fn()) -> Div {
        let id = if cfg!(windows) {
            label.trim()
        } else {
            label.trim_start()
        };
        self.any_button(parent, id, label, variant, [click as usize, 0, 0], &BUTTON_CALLBACK)
    }

    // arg doubles as the element ID, so it must be unique on the page.
    pub fn button_for(
        &self,
        parent: Div,
        arg: &'static str,
        label: &'static str,
        variant: Variant,
        click: fn(&'static str),
    ) -> Div {
        let action = StrAction::words(click as usize, arg);
        self.any_button(parent, arg, label, variant, action, &BUTTON_FOR_CALLBACK)
    }

    // Like button_for, with Phoenix's tooltip when this build has its fields. No click leaves it inert.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn tooltip_button(
        &self,
        parent: Div,
        arg: &'static str,
        label: &'static str,
        variant: Variant,
        tooltip: &'static str,
        click: Option<fn(&'static str)>,
    ) -> Div {
        let click = click.map(|click| (StrAction::words(click as usize, arg), &BUTTON_FOR_CALLBACK));
        self.native_button(parent, arg, label, variant, Size::Sm, click, |button| {
            if let Some(&(text, position)) = TOOLTIP_FIELDS.get() {
                // SAFETY: on a fresh button both tooltip fields are None, so writing them drops nothing.
                // The offsets were checked against the button size.
                unsafe {
                    button
                        .0
                        .as_mut_ptr()
                        .add(text)
                        .cast::<SharedString>()
                        .write_unaligned(SharedString::new(tooltip));
                }
                button.0[position] = 0;
            }
        })
    }

    // An icon-only Mana button that shows its label as a tooltip, or nothing when the icon is unknown.
    // arg doubles as the element ID, so it must be unique on the page.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn icon_button(
        &self,
        parent: Div,
        arg: &'static str,
        icon: &str,
        label: &'static str,
        active: bool,
        click: fn(&'static str),
    ) -> Div {
        let (Some(fields), Some(icon)) = (BUTTON_FIELDS.get(), self::icon(icon)) else {
            return parent;
        };
        let variant = if active { Variant::Primary } else { Variant::IconOnly };
        let action = StrAction::words(click as usize, arg);
        self.native_button(
            parent,
            arg,
            label,
            variant,
            Size::Sm,
            Some((action, &BUTTON_FOR_CALLBACK)),
            |button| {
                button.0[fields.icon..fields.icon + 2].copy_from_slice(&icon.to_le_bytes());
                button.0[fields.icon + 2] = 1;
                if let Some(&(_, position)) = TOOLTIP_FIELDS.get() {
                    button.0[position] = 0;
                }
            },
        )
    }

    pub fn can_paste(&self) -> bool {
        CLIPBOARD.get().is_some()
    }

    // Only inside a button_for click, which provides the app.
    pub fn clipboard_text(&self) -> Option<String> {
        match CLICK_APP.load(Ordering::Relaxed) {
            0 => None,
            app => read_clipboard(app as *mut c_void),
        }
    }

    // A Mana button with a leading icon (an IconName path such as "icons/Trash.svg").
    // A disabled button never calls click. wide fills the parent.
    #[allow(clippy::too_many_arguments)]
    pub fn button_with(
        &self,
        parent: Div,
        label: &'static str,
        variant: Variant,
        size: Size,
        wide: bool,
        icon: Option<&'static str>,
        disabled: bool,
        click: fn(),
    ) -> Div {
        let action = [click as usize, 0, 0];
        self.any_button_with(
            parent,
            label,
            label,
            variant,
            size,
            wide,
            icon,
            disabled,
            action,
            &BUTTON_CALLBACK,
        )
    }

    fn any_button(
        &self,
        parent: Div,
        id: &'static str,
        label: &'static str,
        variant: Variant,
        action: [usize; 3],
        vtable: &'static CallbackVtable,
    ) -> Div {
        self.any_button_with(parent, id, label, variant, Size::Sm, false, None, false, action, vtable)
    }

    #[allow(clippy::too_many_arguments)]
    fn any_button_with(
        &self,
        parent: Div,
        id: &'static str,
        label: &'static str,
        variant: Variant,
        size: Size,
        wide: bool,
        icon: Option<&'static str>,
        disabled: bool,
        action: [usize; 3],
        vtable: &'static CallbackVtable,
    ) -> Div {
        let controls = CONTROLS.get().unwrap();
        let fields = BUTTON_FIELDS.get();
        let icon = icon.and_then(|path| ICONS.get()?.iter().find(|(name, _)| name == path).map(|&(_, id)| id));
        let extra = |button: &mut Button| {
            if let (true, Some(at)) = (wide, controls.button_wide) {
                button.0[at] = 1;
            }
            if let (Some(icon), Some(&ButtonFields { icon: at, .. })) = (icon, fields) {
                button.0[at..at + 2].copy_from_slice(&icon.to_le_bytes());
            }
            if let (true, Some(&ButtonFields { disabled: at, .. })) = (disabled, fields) {
                button.0[at] = 1;
            }
        };
        let click = (!disabled).then_some((action, vtable));
        if disabled && fields.is_none() {
            let dimmed = self.style(self.div(), |style| style.opacity(0.5));
            return self.child(
                parent,
                self.native_button(dimmed, id, label, variant, size, click, extra),
            );
        }
        self.native_button(parent, id, label, variant, size, click, extra)
    }

    #[allow(clippy::too_many_arguments)]
    fn native_button(
        &self,
        mut parent: Div,
        id: &'static str,
        label: &'static str,
        variant: Variant,
        size: Size,
        click: Option<([usize; 3], &'static CallbackVtable)>,
        extra: impl FnOnce(&mut Button),
    ) -> Div {
        let controls = CONTROLS.get().unwrap();
        let builders = &controls.builders;
        let mut button = Button([0; 0x400]);
        let mut out = Div::EMPTY;
        // SAFETY: prepared builders consume native button and div buffers.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(builders.button_new);
            new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &SharedString::new(label));
            button.0[builders.button_variant] = variant as u8;
            button.0[controls.button_scale] = size as u8;
            extra(&mut button);
            if let Some((action, vtable)) = click {
                self.callback(button.0.as_mut_ptr().add(builders.button_click), action, vtable);
            }
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_child_button);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        out
    }

    pub fn flex(&self, mut div: Div) -> Div {
        let mut out = Div::EMPTY;
        // SAFETY: the native builder moves the div into the return buffer.
        unsafe {
            let flex: extern "C" fn(*mut u8, *mut u8) = transmute(BASICS.get().unwrap().div_flex);
            flex(out.0.as_mut_ptr(), div.0.as_mut_ptr());
        }
        out
    }

    pub fn style(&self, mut div: Div, apply: impl FnOnce(Style)) -> Div {
        // SAFETY: the ActionRow style accessor returns this Div's live refinement.
        unsafe {
            let style_mut: extern "C" fn(*mut u8) -> *mut u8 = transmute(BASICS.get().unwrap().style_mut);
            apply(Style {
                ptr: style_mut(div.0.as_mut_ptr()),
                layout: &CONTROLS.get().unwrap().builders.layout,
            });
        }
        div
    }

    /// # Safety
    ///
    /// `refinement` points to a live GPUI StyleRefinement the caller may change.
    pub unsafe fn refine(&self, refinement: *mut u8, apply: impl FnOnce(Style)) {
        apply(Style {
            ptr: refinement,
            layout: &CONTROLS.get().unwrap().builders.layout,
        });
    }

    pub fn gap(&self, div: Div, gap: f32) -> Div {
        self.style(div, |style| style.px::<2>(style.layout.gap, gap))
    }

    pub fn stack(&self, gap: f32) -> Div {
        let div = self.gap(self.flex_col(self.flex(self.div())), gap);
        if cfg!(windows) {
            div
        } else {
            self.style(div, |style| style.width(1.0))
        }
    }

    pub fn center(&self, content: Div) -> Div {
        let content = self.style(content, |style| {
            style.width(1.0);
            style.px::<1>(style.layout.max_size, if cfg!(windows) { 696.0 } else { 640.0 });
        });
        let root = self.style(self.stack(0.0), |style| {
            style.width(1.0);
            style.align_items(AlignItems::Center);
        });
        self.child(root, content)
    }

    pub fn card(&self, gap: f32, padding: f32, color: [f32; 4], bordered: bool) -> Div {
        self.style(self.stack(gap), |style| {
            style.px::<4>(style.layout.padding, padding);
            style.px::<4>(style.layout.corner_radii, 6.0);
            if bordered {
                style.border();
            }
            style.background(color);
        })
    }

    pub fn divider(&self) -> Div {
        self.style(self.div(), |style| {
            style.px::<1>(style.layout.size + 8, 1.0);
            style.background([0.65, 0.05, 0.65, 0.18]);
        })
    }

    /// # Safety
    ///
    /// `element` holds an AnyElement that Phoenix's into_any built and nothing else owns.
    unsafe fn push_element(&self, div: &mut Div, element: &mut [u64; 4]) {
        let basics = BASICS.get().unwrap();
        // SAFETY: the Div's children Vec takes the AnyElement over.
        unsafe {
            let push: extern "C" fn(*mut u8, *mut u64) = transmute(basics.push);
            push(div.0.as_mut_ptr().add(basics.children), element.as_mut_ptr());
        }
    }

    fn hover_refinement(&self, hover: &Hover, apply: impl FnOnce(&Style)) -> *mut u8 {
        // SAFETY: StyleRefinement::default fills a block of its size from Phoenix's allocator. gpui owns
        // the Box<StyleRefinement> once it is written into an element and frees it with that element.
        unsafe {
            let refinement = allocate::<u8>(8, STYLE_REFINEMENT_SIZE);
            let default: extern "C" fn(*mut u8) = transmute(hover.default);
            default(refinement);
            apply(&Style {
                ptr: refinement,
                layout: &CONTROLS.get().unwrap().builders.layout,
            });
            refinement
        }
    }

    fn svg_layer(&self, div: Div, asset: &'static str, layout: impl FnOnce(&Style)) -> Div {
        self.hover_svg_layer(div, asset, None, layout)
    }

    // hover is the text color the svg takes while the pointer is over it.
    fn hover_svg_layer(
        &self,
        mut div: Div,
        asset: &'static str,
        hover: Option<[f32; 4]>,
        layout: impl FnOnce(&Style),
    ) -> Div {
        let controls = &CONTROLS.get().unwrap().builders;
        let basics = BASICS.get().unwrap();
        let Ok(svg) = &controls.svg else {
            return div;
        };
        let mut initial = Svg([0; 0x600]);
        let mut art = Svg([0; 0x600]);
        let mut element = [0u64; 4];
        // SAFETY: all builders and their buffers follow the native bundled SVG path.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8) = transmute(svg.new);
            let path: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(svg.path);
            let into_any: extern "C" fn(*mut u64, *mut u8) = transmute(svg.into_any);
            new(initial.0.as_mut_ptr(), basics.location as *const u8);
            path(art.0.as_mut_ptr(), initial.0.as_mut_ptr(), asset.as_ptr(), asset.len());
            let ptr = art.0.as_ptr().add(svg.style_box).cast::<*mut u8>().read_unaligned();
            let style = Style {
                ptr,
                layout: &controls.layout,
            };
            style.put(style.layout.position, 1u8);
            style.some(style.layout.text_color, [0.0f32, 0.0, 1.0, 1.0]);
            layout(&style);
            if let (Some(color), Some(hover)) = (hover, HOVER.get()) {
                let refinement = self.hover_refinement(hover, |style| style.some(style.layout.text_color, color));
                art.0
                    .as_mut_ptr()
                    .add(hover.style)
                    .cast::<*mut u8>()
                    .write_unaligned(refinement);
            }
            into_any(element.as_mut_ptr(), art.0.as_mut_ptr());
        }
        // SAFETY: into_any just built the AnyElement in element, and the Div takes it over.
        unsafe { self.push_element(&mut div, &mut element) };
        div
    }

    pub fn recognition_card(&self, pattern: &'static str, mascot: &'static str, height: f32, color: [f32; 4]) -> Div {
        let donations = pattern == crate::components::artwork::DONATIONS;
        let card = self.style(
            self.card(7.0, if cfg!(windows) { 20.0 } else { 18.0 }, color, !donations),
            |style| {
                style.px::<1>(style.layout.min_size + 8, height);
                style.put(style.layout.overflow, [2u8; 2]); // Hidden in both axes.
            },
        );
        let card = self.svg_layer(card, pattern, |style| {
            // GPUI fits SVGs inside their bounds. Extend the donation art into the clipped edges.
            if donations {
                style.lengths::<4>(style.layout.inset, locate::Length::Percent(-0.05));
                style.lengths::<2>(style.layout.size, locate::Length::Percent(1.1));
            } else {
                style.px::<4>(style.layout.inset, 0.0);
                style.lengths::<2>(style.layout.size, locate::Length::Percent(1.0));
            }
            style.put(style.layout.text_color + 4, [0.0f32, 0.0, 1.0, 0.70]);
        });
        let mascot = self.style(self.image(mascot, 56.0), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, 24.0);
            style.px::<1>(style.layout.inset + 8, 22.0);
        });
        self.child(card, mascot)
    }

    pub fn image(&self, asset: &'static str, size: f32) -> Div {
        self.raster(asset, size, 0.0)
    }

    pub fn rounded_image(&self, asset: &'static str, size: f32) -> Div {
        self.raster(asset, size, size / 2.0)
    }

    fn raster(&self, asset: &'static str, size: f32, radius: f32) -> Div {
        let mut layer = self.style(self.div(), |style| style.px::<2>(style.layout.size, size));
        let controls = &CONTROLS.get().unwrap().builders;
        let Ok(raster) = &controls.raster else {
            return layer;
        };
        let fourth = match raster.fourth {
            RasterArg::Location => BASICS.get().unwrap().location,
            RasterArg::App => IMAGE_APP.load(Ordering::Relaxed),
        };
        if fourth == 0 {
            IMAGE_SKIP_LOGGED.log(|| "settings: images skipped, no app outside a native render".to_owned());
            return layer;
        }
        let mut img = Svg([0; 0x600]);
        let mut out = Div::EMPTY;
        // SAFETY: the decoded builders construct and consume the host Img. The last
        // argument is what the balance card passes there: its Location, or the App.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, usize) = transmute(raster.construct);
            let add: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(raster.add);
            new(img.0.as_mut_ptr(), asset.as_ptr(), asset.len(), fourth);
            let ptr = img.0.as_ptr().add(raster.style_box).cast::<*mut u8>().read_unaligned();
            let style = Style {
                ptr,
                layout: &controls.layout,
            };
            style.px::<2>(controls.layout.size, size);
            if radius > 0.0 {
                style.px::<4>(controls.layout.corner_radii, radius);
            }
            add(out.0.as_mut_ptr(), layer.0.as_mut_ptr(), img.0.as_mut_ptr());
        }
        out
    }

    pub fn hover_icon(&self, asset: &'static str, size: f32, color: [f32; 4], hover: [f32; 4]) -> Div {
        let group = self.style(self.div(), |style| style.px::<2>(style.layout.size, size));
        self.hover_svg_layer(group, asset, Some(hover), |style| {
            style.px::<4>(style.layout.inset, 0.0);
            style.px::<2>(style.layout.size, size);
            style.put(style.layout.text_color + 4, color);
        })
    }

    pub fn card_text(&self, text: &'static str, size: f32, bold: bool, ink: Ink) -> Div {
        let lightness = match ink {
            Ink::Light => 1.0,
            Ink::Dark => 0.10,
        };
        let color = [0.0, 0.0, lightness, 1.0];
        let line = self.text(
            text,
            if cfg!(windows) { size } else { size + 3.0 },
            if bold { 700.0 } else { 0.0 },
            color,
        );
        self.style(line, |style| style.width(0.80))
    }

    pub fn text(&self, text: &'static str, size: f32, weight: f32, color: [f32; 4]) -> Div {
        let mut line = self.style(self.div(), |style| {
            style.px::<1>(style.layout.font_size, size);
            if weight > 0.0 {
                style.some(style.layout.font_weight, weight);
            }
            style.some(style.layout.text_color, color);
        });
        let mut out = Div::EMPTY;
        let mut child = SharedString::new(text);
        // SAFETY: the native builder appends the borrowed string element and moves the Div to out.
        unsafe {
            let add: extern "C" fn(*mut u8, *mut u8, *mut SharedString) =
                transmute(BASICS.get().unwrap().div_child_text);
            add(out.0.as_mut_ptr(), line.0.as_mut_ptr(), &mut child);
        }
        out
    }

    // Without a color the text takes its parent's.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn inline_text(&self, text: &'static str, size: f32, color: Option<[f32; 4]>) -> Div {
        let mut line = self.style(self.div(), |style| {
            style.px::<1>(style.layout.font_size, size);
            if let Some(color) = color {
                style.some(style.layout.text_color, color);
            }
        });
        let mut out = Div::EMPTY;
        let mut child = SharedString::new(text);
        // SAFETY: the native builder appends the borrowed string element and moves the Div to out.
        unsafe {
            let add: extern "C" fn(*mut u8, *mut u8, *mut SharedString) =
                transmute(BASICS.get().unwrap().div_child_text);
            add(out.0.as_mut_ptr(), line.0.as_mut_ptr(), &mut child);
        }
        out
    }

    pub fn action_row(&self, equal_width: bool, backplate: Option<[f32; 4]>, actions: &[Action]) -> Div {
        let mut row = self.style(self.flex(self.div()), |style| {
            if cfg!(windows) {
                style.px::<2>(style.layout.gap, if equal_width { 0.0 } else { 8.0 });
            } else {
                style.px::<2>(style.layout.gap, 6.0);
                if equal_width {
                    style.put(style.layout.flex_wrap, 1u8);
                }
            }
        });
        let (icon_width, icon_size) = if cfg!(windows) { (28.0, 18.0) } else { (20.0, 14.0) };
        for &(label, icon, label_width, click) in actions {
            let mut cell = self.div();
            if equal_width {
                cell = self.style(cell, |style| {
                    if cfg!(windows) {
                        style.width(1.0 / 3.0);
                        style.px::<4>(style.layout.padding, 3.0);
                    } else {
                        style.px::<1>(style.layout.flex_basis, 0.0);
                        style.grow();
                        style.px::<1>(style.layout.min_size, 200.0);
                    }
                });
            }
            if let Some(color) = backplate {
                cell = self.style(cell, |style| {
                    style.px::<4>(style.layout.corner_radii, 6.0);
                    style.background(color);
                });
            }
            let button = self.button(cell, label, Variant::Secondary, click);
            if icon.is_empty() {
                row = self.child(row, button);
                continue;
            }
            let layer = self.style(self.flex(self.div()), |style| {
                style.put(style.layout.position, 1u8);
                style.px::<4>(style.layout.inset, 0.0);
                style.align_items(AlignItems::Center);
                style.justify_content(Align::Center);
            });
            let group = self.style(self.div(), |style| {
                style.px::<1>(style.layout.size, label_width + icon_width);
                style.px::<1>(style.layout.size + 8, icon_size);
            });
            let glyph = self.svg_layer(group, icon, |style| {
                style.px::<4>(style.layout.inset, 0.0);
                if label.ends_with('\u{2003}') {
                    style.px::<1>(style.layout.inset + 24, label_width + icon_width - icon_size);
                }
                style.px::<2>(style.layout.size, icon_size);
                if icon == "icons/HeartOutline.svg" {
                    style.put(style.layout.text_color + 4, [0.91f32, 0.75, 0.71, 1.0]);
                }
            });
            row = self.child(row, self.child(button, self.child(layer, glyph)));
        }
        row
    }

    pub fn switch_row(
        &self,
        id: &'static str,
        title: &'static str,
        description: &'static str,
        checked: bool,
        change: fn(&'static str, bool),
    ) -> Div {
        self.switch_with(id, title, description, checked, Access::Enabled, change)
    }

    // A disabled switch never calls change. Without the native flag it is dimmed instead.
    pub fn switch_with(
        &self,
        id: &'static str,
        title: &'static str,
        description: &'static str,
        checked: bool,
        access: Access,
        change: fn(&'static str, bool),
    ) -> Div {
        let disabled = match access {
            Access::Enabled => false,
            Access::Disabled => true,
        };
        let change: fn(&'static str, bool) = if disabled { |_, _| {} } else { change };
        let controls = CONTROLS.get().unwrap();
        let mut switch = Switch([0; 0x258]);
        let mut out = Div::EMPTY;
        let ptr = switch.0.as_mut_ptr();
        // SAFETY: the identified optional strings and callback are empty in Switch::new.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, u8) -> *mut u8 = transmute(controls.builders.switch_new);
            new(ptr, id.as_ptr(), id.len(), checked as u8);
            if !title.is_empty() {
                ptr.add(controls.switch_label)
                    .cast::<SharedString>()
                    .write_unaligned(SharedString::new(title));
                ptr.add(controls.switch_description)
                    .cast::<SharedString>()
                    .write_unaligned(SharedString::new(description));
            }
            if let (true, Some(&at)) = (disabled, SWITCH_DISABLED.get()) {
                *ptr.add(at) = 1;
            }
            self.callback(
                ptr.add(controls.builders.switch_change),
                StrAction::words(change as usize, id),
                &SWITCH_CALLBACK,
            );
            let into_div: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(controls.builders.switch_into_div);
            into_div(out.0.as_mut_ptr(), ptr);
        }
        if !disabled || SWITCH_DISABLED.get().is_some() {
            return out;
        }
        self.style(out, |style| style.opacity(0.5))
    }

    pub fn div(&self) -> Div {
        let basics = BASICS.get().unwrap();
        let mut d = Div::EMPTY;
        // SAFETY: calling Discord's div_new with its native ABI.
        unsafe {
            let f: extern "C" fn(*mut u8, *const u8) -> *mut u8 = transmute(basics.div_new);
            f(d.0.as_mut_ptr(), basics.location as *const u8);
        }
        d
    }

    pub fn flex_col(&self, mut d: Div) -> Div {
        let mut out = Div::EMPTY;
        // SAFETY: div_flex_col(sret, self); copies the 0x88 handle self->sret.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(BASICS.get().unwrap().flex_col);
            f(out.0.as_mut_ptr(), d.0.as_mut_ptr());
        }
        out
    }

    pub fn text_block(&self, title: &'static str, subtitle: &'static str) -> Div {
        let (title, subtitle) = (SharedString::new(title), SharedString::new(subtitle));
        if !cfg!(windows) {
            let mut parent = self.flex_col(self.flex(self.div()));
            for mut text in [title, subtitle] {
                let mut out = Div::EMPTY;
                unsafe {
                    let add: extern "C" fn(*mut u8, *mut u8, *mut SharedString) =
                        transmute(BASICS.get().unwrap().div_child_text);
                    add(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), &mut text);
                }
                parent = out;
            }
            return parent;
        }
        let mut out = Div::EMPTY;
        // SAFETY: text_block(sret, *const SharedString, *const SharedString).
        unsafe {
            let f: extern "C" fn(*mut u8, *const SharedString, *const SharedString) -> *mut u8 =
                transmute(BASICS.get().unwrap().text_block);
            f(out.0.as_mut_ptr(), &title, &subtitle);
        }
        out
    }

    pub fn child(&self, mut parent: Div, mut child: Div) -> Div {
        let mut out = Div::EMPTY;
        // SAFETY: div_child_div(sret, self, child); child is converted and pushed
        // into self's children, then self is copied to sret.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8 = transmute(BASICS.get().unwrap().div_child);
            f(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), child.0.as_mut_ptr());
        }
        out
    }

    // element holds an AnyElement Phoenix built, which the Div takes over.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn push_any(&self, mut div: Div, element: &mut [u64; 4]) -> Div {
        // SAFETY: the caller passes an AnyElement that Phoenix's into_any built and nothing else owns.
        unsafe { self.push_element(&mut div, element) };
        div
    }

    #[allow(clippy::wrong_self_convention)]
    pub fn into_any(&self, mut d: Div, sret: *mut u8) {
        // SAFETY: sret points at the 32-byte AnyElement slot handed to the hook.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(BASICS.get().unwrap().into_any);
            f(sret, d.0.as_mut_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::decoded;
    use crate::utils::pins::{Id, Offset, Pins};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SWITCH: AtomicUsize = AtomicUsize::new(0);

    fn change(id: &'static str, checked: bool) {
        SWITCH.store(id.len() * 2 + usize::from(checked), Ordering::Relaxed);
    }

    #[test]
    fn switch_callback_forwards_id_and_value() {
        let id = "abc";
        let action = [
            change as fn(&'static str, bool) as usize,
            id.as_ptr() as usize,
            id.len(),
        ];
        let invoke: unsafe extern "C" fn(*const [usize; 3], bool, *mut c_void, *mut c_void) =
            unsafe { transmute(SWITCH_CALLBACK.call_mut) };
        unsafe { invoke(&action, true, std::ptr::null_mut(), std::ptr::null_mut()) };
        assert_eq!(SWITCH.load(Ordering::Relaxed), 7);
    }

    #[test]
    fn locates_hover_style() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let basics = locate::basics(&image, anchor(&image, b"set-devmode").unwrap()).unwrap();
            let hover = prepare_hover(&image, basics.text_block).unwrap();
            let mut pins = Pins::open(&image, "gpui.hover");
            pins.address("default_style", hover.default);
            pins.pin("style_offset", Offset(hover.style));
            pins.pin("behaviour_offset", Offset(hover.behaviour));
            pins.pin("scroll_offset", hover.scroll.map(Offset));
        }
    }

    #[test]
    fn locates_the_button_tooltip_fields() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let (text, position) =
                prepare_tooltip_fields(&image, size_of::<Button>()).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "gpui.tooltip");
            pins.pin("text_offset", Offset(text));
            pins.pin("position_offset", Offset(position));
        }
    }

    #[test]
    fn notify_reads_only_the_two_id_halves_before_its_first_call() {
        const CALL: [u8; 5] = [0xE8, 0, 0, 0, 0];
        let args = [Register::RCX, Register::RDX, Register::R8, Register::R9];
        let args32 = [Register::ECX, Register::EDX, Register::R8D, Register::R9D];
        let check = |head: &[u8]| {
            let code = decoded(0x1000, &[head, &CALL[..]].concat());
            entity_id_halves(&code, args, args32)
        };
        let copies = [0x45, 0x89, 0xC6, 0x41, 0x89, 0xD7, 0x48, 0x89, 0xCF];
        assert_eq!(check(&copies), Ok(()));
        let reused = [
            0x45, 0x89, 0xC1, 0x41, 0x89, 0xD0, 0x48, 0x8D, 0x91, 0x78, 0x05, 0, 0, 0x44, 0x89, 0x8D, 0x84, 0, 0, 0,
        ];
        assert_eq!(check(&reused), Ok(()));
        assert_eq!(
            check(&[0x48, 0x89, 0xD6]),
            Err("0x1000 reads a whole id argument".to_owned())
        );
        assert_eq!(check(&[0x84, 0xD2]), Err("0x1000 reads a whole id argument".to_owned()));
        assert_eq!(
            check(&[]),
            Err("0x1000 does not read both id halves before its first call".to_owned())
        );
        assert_eq!(
            check(&[&copies[..], &[0x4C, 0x89, 0xC8]].concat()),
            Err("0x1000 reads a fourth argument".to_owned())
        );
    }

    #[test]
    fn locates_dismiss() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let basics = locate::basics(&image, anchor(&image, b"set-devmode").unwrap()).unwrap();
            let (mouse_down, element_id, views, notify) = prepare_dismiss(&image, basics.into_any).unwrap();
            assert!(views[0] < views[1], "{variable}");
            let mut pins = Pins::open(&image, "gpui.dismiss");
            pins.pin("mouse_down_offset", Offset(mouse_down));
            pins.pin("element_id_offset", Offset(element_id));
            pins.address("app_notify", notify);
            pins.list("view_offsets", views.map(Offset));
        }
    }

    #[test]
    fn locates_overlay() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let basics = locate::basics(&image, anchor(&image, b"set-devmode").unwrap()).unwrap();
            let overlay = prepare_overlay(&image, basics.style_mut).unwrap();
            let mut pins = Pins::open(&image, "gpui.overlay");
            pins.address("deferred_into_any", overlay.into_any);
            pins.pin("interactivity_offset", Offset(overlay.interactivity));
        }
    }

    #[test]
    fn locates_clipboard() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let clipboard = prepare_clipboard(&image).unwrap();
            let mut pins = Pins::open(&image, "gpui.clipboard");
            pins.address("read", clipboard.read);
            pins.address("text", clipboard.text);
            pins.addresses("item_drops", clipboard.item_drops);
            pins.addresses("text_drops", clipboard.text_drops);
        }
    }

    #[test]
    fn locates_controls() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = anchor(&image, b"set-devmode").unwrap();
            let basics = locate::basics(&image, developer_mode).unwrap();
            let controls = controls(&image, developer_mode, &basics).unwrap();
            let mut pins = Pins::open(&image, "gpui.controls");
            pins.pin("switch_label_offset", Offset(controls.switch_label));
            pins.pin("switch_description_offset", Offset(controls.switch_description));
            pins.pin("button_scale_offset", Offset(controls.button_scale));
            pins.pin("button_wide_offset", controls.button_wide.map(Offset));
        }
    }

    #[test]
    fn locates_button_and_switch_fields() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = anchor(&image, b"set-devmode").unwrap();
            let basics = locate::basics(&image, developer_mode).unwrap();
            let controls = controls(&image, developer_mode, &basics).unwrap();
            let builders = &controls.builders;
            let fields = prepare_button_fields(&image, builders.button_size).unwrap();
            let disabled = prepare_switch_disabled(&image, builders.switch_new, builders.switch_size).unwrap();
            let names = locate::icon_names(&image, "icons/Settings.svg").unwrap();
            let mut pins = Pins::open(&image, "gpui.fields");
            pins.pin("button_icon_offset", Offset(fields.icon));
            pins.pin("button_disabled_offset", Offset(fields.disabled));
            pins.pin("switch_disabled_offset", Offset(disabled));
            for (pin, path) in [
                ("icons.refresh", "icons/Refresh.svg"),
                ("icons.cloud_upload", "icons/CloudUpload.svg"),
                ("icons.cloud_download", "icons/CloudDownload.svg"),
                ("icons.trash", "icons/Trash.svg"),
                ("icons.skull", "icons/Skull.svg"),
                ("icons.checkmark_large_bold", "icons/CheckmarkLargeBold.svg"),
            ] {
                let id = names.iter().find(|(name, _)| name == path).unwrap().1;
                pins.pin(pin, Id(usize::from(id)));
            }
        }
    }
}
