//! Plugin buttons in the composer's native action row, before Phoenix's own.

use core::ffi::c_void;
use std::collections::{BTreeSet, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use serde_json::json;

use crate::components::gpui::{self, Div, Gpui};
use crate::plugin_api::extensions::{self, ExtensionEntry};
use crate::utils::arguments::{self, Abi};
use crate::utils::arm64::{self, Ins};
use crate::utils::image::Image;

pub const MENU_OWNER: &str = "ChatInputButtonAPI";

static APPEND: AtomicUsize = AtomicUsize::new(0);
static COMPOSER_TRAMP: AtomicUsize = AtomicUsize::new(0);
static COMPOSER_CHANNEL: AtomicU64 = AtomicU64::new(0);
pub static MAIN_CHANNEL: AtomicU64 = AtomicU64::new(0);

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

fn intern(s: &str) -> &'static str {
    let mut guard = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

fn on_chat_button_click(arg: &'static str) {
    dispatch_chat_button_event("equicord:extension-click", arg);
}

fn on_chat_button_right_click(arg: &'static str, _app: *mut c_void) {
    dispatch_chat_button_event("equicord:extension-context", arg);
}

fn on_chat_button_middle_click(arg: &'static str, _app: *mut c_void) {
    dispatch_chat_button_event("equicord:extension-aux", arg);
}

fn dispatch_chat_button_event(event: &str, arg: &str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::plugin_api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    crate::bridge::dispatch_event(event, payload);
}

fn display_label(entry: &ExtensionEntry) -> String {
    let raw = entry.meta["label"]
        .as_str()
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
        .or_else(|| entry.meta["title"].as_str())
        .unwrap_or(&entry.id)
        .trim();
    if raw.is_empty() {
        entry.id.clone()
    } else if raw.chars().count() > 24 {
        let mut s: String = raw.chars().take(23).collect();
        s.push('…');
        s
    } else {
        raw.to_owned()
    }
}

fn add_buttons(g: &Gpui, mut strip: Div, entries: &[ExtensionEntry]) -> Div {
    for entry in entries {
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let owner = intern(&entry.owner);
            let id = intern(&entry.id);
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                g,
                "chat_button",
                owner,
                id,
                &entry.meta["node"],
            );
            strip = g.child(strip, rendered);
            continue;
        }
        let arg = intern(&format!("chat_button\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
        let disabled = entry.meta["disabled"].as_bool().unwrap_or(false);
        let btn = if let (Some(icon_path), false) = (icon, show_label) {
            let tooltip = intern(
                &entry.meta["tooltip"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
                    .map_or_else(|| display_label(entry), |text| text.chars().take(160).collect()),
            );
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            if disabled {
                let glyph = g.hover_icon(icon_path, 16.0, color, color);
                let area = g.style(g.flex(g.div()), |style| {
                    style.px::<2>(style.layout.size, 24.0);
                    style.flex_shrink(0.0);
                    style.put(style.layout.align_items, 4u8);
                    style.put(style.layout.justify_content, 4u8);
                    style.put(style.layout.opacity, 1u32);
                    style.put(style.layout.opacity + 4, 0.5f32);
                });
                strip = g.child(strip, g.child(area, glyph));
                continue;
            }
            g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                24.0,
                16.0,
                4.0,
                color,
                hover,
                bg,
                on_chat_button_click,
            )
        } else {
            let label = intern(&display_label(entry));
            let variant = Gpui::slot_button_variant(&entry.meta);
            if disabled {
                strip = g.button_for_with(strip, arg, label, variant, 0, true, on_chat_button_click);
                continue;
            }
            g.button_for_icon(g.div(), arg, label, variant, 0, icon, on_chat_button_click)
        };
        let btn = if entry.meta["contextMenu"].as_bool().unwrap_or(false) {
            g.attach_right_click(btn, arg, on_chat_button_right_click)
        } else {
            btn
        };
        let btn = if entry.meta["auxClick"].as_bool().unwrap_or(false) {
            g.attach_middle_click(btn, arg, on_chat_button_middle_click)
        } else {
            btn
        };
        strip = g.child(strip, btn);
    }
    strip
}

extern "C" fn prepend(parent: *mut Div, list: *const [usize; 3]) {
    // SAFETY: `list` is the header of the native action list the append is about to consume.
    if !gpui::is_ready() || unsafe { (*list)[2] } == 0 {
        return;
    }
    let main_channel = MAIN_CHANNEL.load(Ordering::Relaxed);
    let main = main_channel == 0 || COMPOSER_CHANNEL.load(Ordering::Relaxed) == main_channel;
    let entries: Vec<_> = extensions::visible_for_slot("chat_button")
        .into_iter()
        .filter(|entry| main || entry.meta["chat"].as_str() != Some("main"))
        .collect();
    if entries.is_empty() {
        return;
    }
    // SAFETY: the render moved its row into `parent` for the append. Move it through the native builders and write it back.
    let row = unsafe { parent.read() };
    unsafe { parent.write(add_buttons(&Gpui, row, &entries)) };
}

pub fn sync_menu() {
    if APPEND.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut owners: Vec<(String, bool)> = Vec::new();
    for entry in extensions::all_entries()
        .into_iter()
        .filter(|e| e.slot == "chat_button")
    {
        match owners.iter_mut().find(|(owner, _)| *owner == entry.owner) {
            Some((_, shown)) => *shown |= !entry.hidden,
            None => owners.push((entry.owner, !entry.hidden)),
        }
    }
    if owners.is_empty() {
        extensions::unregister(MENU_OWNER, "context_menu", "textarea-context", "vc-chat-buttons");
        return;
    }
    let children: Vec<_> = owners
        .into_iter()
        .map(|(owner, shown)| json!({ "id": owner, "label": owner, "checked": shown }))
        .collect();
    let meta = json!({ "label": "Vencord Buttons", "before": "Send Message Button", "children": children });
    if let Err(err) = extensions::register(MENU_OWNER, "context_menu", "textarea-context", "vc-chat-buttons", meta) {
        crate::log(&format!("chat_bar: {err}"));
    }
}

pub fn toggle(owner: &str) {
    let entries: Vec<_> = extensions::all_entries()
        .into_iter()
        .filter(|e| e.slot == "chat_button" && e.owner == owner)
        .collect();
    let hide = entries.iter().any(|e| !e.hidden);
    for entry in entries {
        extensions::set_hidden("chat_button", owner, &entry.id, hide);
    }
}

struct Row {
    render: usize,
    caller: usize,
    site: usize,
    append: usize,
}

fn action_row(image: &Image) -> Result<Row, String> {
    let refs = |marker| {
        image
            .find(marker)
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .collect::<BTreeSet<_>>()
    };
    let field = refs(b"composer-field");
    let area = refs(b"composer-area");
    let mut renderers = refs(b"composer-send-fg")
        .into_iter()
        .filter_map(|site| image.function_bounds(site).map(|(start, end)| (start, end, site)))
        .filter_map(|(start, end, send)| {
            let field = *field.range(send..end).next()?;
            let area = *area.range(field..end).next()?;
            Some((start, end, send, field, area))
        });
    let (render, end, send, field, area) = renderers
        .next()
        .filter(|_| renderers.next().is_none())
        .ok_or("composer render with send, field and area IDs unavailable")?;
    let abi = arguments::abi(image).map_err(|err| err.describe("composer render"))?;
    let (site, append) = match abi {
        Abi::Arm64 => arm64_append(image, render, end, send..field, field..area)?,
        Abi::Win64 | Abi::SysV => x86_append(image, abi, render, end, send..field, field..area)?,
    };
    let caller = image
        .only_caller(render)
        .and_then(|site| image.function_start(site))
        .ok_or("composer render caller not unique")?;
    if !matches!(abi, Abi::Arm64) {
        arguments::forwards(image, caller, 6).map_err(|err| err.describe("composer render caller"))?;
    }
    Ok(Row {
        render,
        caller,
        site,
        append,
    })
}

fn x86_append(
    image: &Image,
    abi: Abi,
    render: usize,
    end: usize,
    filled: std::ops::Range<usize>,
    calls: std::ops::Range<usize>,
) -> Result<(usize, usize), String> {
    use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

    let (list_arg, size_arg) = match abi {
        Abi::Win64 => (Register::R8, Register::R8D),
        _ => (Register::RDX, Register::EDX),
    };
    let decode = |start, end| {
        image.read(start, end - start).map(|bytes| {
            Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
                .into_iter()
                .collect::<Vec<_>>()
        })
    };
    let code = decode(render, end).ok_or("composer code unavailable")?;
    let frame = |ins: &Instruction| {
        matches!(ins.memory_base(), Register::RBP | Register::RSP) && ins.memory_index() == Register::None
    };
    let stride = |ins: &Instruction| {
        ins.mnemonic() == Mnemonic::Shl && ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == 5
    };
    let mut candidates = code.iter().enumerate().filter_map(|(index, call)| {
        let site = call.ip() as usize;
        if !calls.contains(&site) {
            return None;
        }
        let target = match call.code() {
            Code::Call_rel32_64 => call.near_branch_target() as usize,
            Code::Call_rm64 if call.memory_base() == Register::RIP => {
                image.read_uint(call.memory_displacement64() as usize, 8)?
            }
            _ => return None,
        };
        // The call's third argument points at a frame copy of the stock action list's Vec<AnyElement> header.
        let window = &code[index.checked_sub(12)?..index];
        let header = window
            .iter()
            .rev()
            .find(|ins| ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == list_arg)?;
        let at = window.iter().position(|store| {
            store.code() == Code::Mov_rm64_r64 && store.memory_base() == list_arg && store.memory_displacement64() == 16
        })?;
        let len = window[..at]
            .iter()
            .rev()
            .find(|load| load.code() == Code::Mov_r64_rm64 && load.op0_register() == window[at].op1_register())?;
        if !frame(header) || !frame(len) {
            return None;
        }
        let list = len.memory_displacement64().wrapping_sub(16);
        // The renderer fills that list with 32-byte erased children after the send control.
        let seeded = code.iter().enumerate().any(|(i, load)| {
            filled.contains(&(load.ip() as usize))
                && load.code() == Code::Mov_r64_rm64
                && frame(load)
                && load.memory_displacement64() == list.wrapping_add(8)
                && code[i + 1..].iter().take(5).any(stride)
        });
        if !seeded {
            return None;
        }
        let (start, end) = image.function_bounds(target)?;
        if start != target {
            return None;
        }
        let body = decode(start, end)?;
        // Native append walks the vector in AnyElement strides and moves a full Div to the output.
        let consumes_vec = body.windows(4).any(|ops| {
            let [capacity, pointer, len, shift] = ops else {
                return false;
            };
            [capacity, pointer, len].iter().zip([0, 8, 16]).all(|(load, offset)| {
                load.code() == Code::Mov_r64_rm64
                    && load.memory_base() == list_arg
                    && load.memory_displacement64() == offset
            }) && stride(shift)
                && shift.op0_register() == len.op0_register()
        });
        let returns_div = body.iter().any(|ins| {
            ins.code() == Code::Mov_r32_imm32
                && ins.op0_register() == size_arg
                && ins.immediate32() as usize == size_of::<Div>()
        });
        (consumes_vec && returns_div).then_some((site, target))
    });
    candidates
        .next()
        .filter(|_| candidates.next().is_none())
        .ok_or_else(|| "native composer action list append unavailable or ambiguous".to_owned())
}

fn arm64_append(
    image: &Image,
    render: usize,
    end: usize,
    filled: std::ops::Range<usize>,
    calls: std::ops::Range<usize>,
) -> Result<(usize, usize), String> {
    const SP: u8 = 31;
    let decode = |start: usize, end: usize| {
        image.read(start, end - start).map(|bytes| {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .map(|(i, chunk)| {
                    let (at, word) = (start + i * 4, u32::from_le_bytes(*chunk));
                    (at, word, arm64::decode(word, at))
                })
                .collect::<Vec<_>>()
        })
    };
    let code = decode(render, end).ok_or("composer code unavailable")?;
    // add xd, xn, xm, lsl #5
    let stride = |word: u32| word & 0xffe0_fc00 == 0x8b00_1400;
    let mut candidates = code.iter().enumerate().filter_map(|(index, &(site, _, call))| {
        let Ins::Bl(target) = call else {
            return None;
        };
        if !calls.contains(&site) {
            return None;
        }
        // x1 points at a stack copy of the stock action list's Vec<AnyElement> header.
        let window = &code[index.checked_sub(12)?..index];
        let mut header = None;
        for &(_, word, ins) in window {
            header = match ins {
                Ins::Add {
                    rd: 1,
                    rn: SP,
                    imm,
                    flags: false,
                } => Some(imm),
                Ins::Add {
                    rd: 1,
                    rn: 1,
                    imm,
                    flags: false,
                } => header.map(|base| base + imm),
                _ if arm64::writes_gpr(word, 1) => None,
                _ => header,
            };
        }
        let header = header?;
        let at = window.iter().position(|&(_, _, ins)| {
            matches!(ins, Ins::Store { rn: SP, offset, simd: false, .. } if offset == header + 16)
        })?;
        let Ins::Store { rt, .. } = window[at].2 else {
            return None;
        };
        let (_, _, len) = *window[..at]
            .iter()
            .rev()
            .find(|&&(_, word, _)| arm64::writes_gpr(word, rt))?;
        let Ins::Load {
            rn: SP,
            offset,
            simd: false,
            ..
        } = len
        else {
            return None;
        };
        let list = offset - 16;
        // The renderer fills that list with 32-byte erased children after the send control.
        let seeded = code.iter().enumerate().any(|(i, &(at, _, load))| {
            filled.contains(&at)
                && matches!(load, Ins::Load { rn: SP, offset, simd: false, .. } if offset == list + 8)
                && code[i + 1..].iter().take(5).any(|&(_, word, _)| stride(word))
        });
        if !seeded {
            return None;
        }
        let (start, end) = image.function_bounds(target)?;
        if start != target {
            return None;
        }
        let body = decode(start, end)?;
        // Native append walks the vector in AnyElement strides and moves a full Div to the output in x8.
        let consumes_vec = body.windows(2).any(|ops| {
            matches!(ops[0].2, Ins::Load { rn: 1, offset: 16, simd: false, .. }) && stride(ops[1].1)
        });
        let returns_div = body.iter().any(|&(_, _, out)| {
            let Ins::MovReg { rd, rm: 8 } = out else {
                return false;
            };
            body.iter().any(|&(_, _, store)| {
                matches!(store, Ins::Store { rn, offset, simd: false, .. } if rn == rd && offset as usize == size_of::<Div>() - 8)
            })
        });
        (consumes_vec && returns_div).then_some((site, target))
    });
    candidates
        .next()
        .filter(|_| candidates.next().is_none())
        .ok_or_else(|| "native composer action list append unavailable or ambiguous".to_owned())
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_composer_entry();
    fn eq_chat_row_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_composer_entry",
    ".p2align 2",
    "_eq_composer_entry:",
    "    adrp x16, {channel}@PAGE",
    "    str x1, [x16, {channel}@PAGEOFF]",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    br x16",
    ".globl _eq_chat_row_entry",
    ".p2align 2",
    "_eq_chat_row_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    str x8, [sp, #32]",
    "    bl {prepend}",
    "    ldp x0, x1, [sp, #16]",
    "    ldr x8, [sp, #32]",
    "    ldp x29, x30, [sp], #48",
    "    adrp x16, {append}@PAGE",
    "    ldr x16, [x16, {append}@PAGEOFF]",
    "    br x16",
    channel = sym COMPOSER_CHANNEL,
    tramp = sym COMPOSER_TRAMP,
    prepend = sym prepend,
    append = sym APPEND,
);

#[cfg(target_arch = "x86_64")]
type Compose = extern "C-unwind" fn(usize, usize, u64, usize, usize, usize) -> usize;

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn compose(out: usize, pane: usize, channel: u64, a: usize, b: usize, c: usize) -> usize {
    COMPOSER_CHANNEL.store(channel, Ordering::Relaxed);
    // SAFETY: set before the entry is patched.
    let original: Compose = unsafe { std::mem::transmute(COMPOSER_TRAMP.load(Ordering::Acquire)) };
    original(out, pane, channel, a, b, c)
}

#[cfg(target_arch = "x86_64")]
type Append = unsafe extern "C-unwind" fn(*mut Div, *mut Div, *const [usize; 3]) -> *mut Div;

#[cfg(target_arch = "x86_64")]
unsafe extern "C-unwind" fn append(out: *mut Div, parent: *mut Div, list: *const [usize; 3]) -> *mut Div {
    prepend(parent, list);
    // SAFETY: set before the call site is patched, and these operands belong to the native append.
    unsafe {
        let original: Append = std::mem::transmute(APPEND.load(Ordering::Acquire));
        original(out, parent, list)
    }
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::{Hook, replace_direct_call};
    let row = match action_row(image) {
        Ok(row) => row,
        Err(err) => return format!("chat_bar: {err}"),
    };
    #[cfg(target_arch = "aarch64")]
    let (compose, append) = (
        eq_composer_entry as *const () as usize,
        eq_chat_row_entry as *const () as usize,
    );
    #[cfg(target_arch = "x86_64")]
    let (compose, append) = (compose as *const () as usize, append as *const () as usize);
    // SAFETY: `row.caller` is the composer render's only caller. On x86-64 it reads the six arguments the
    // detour forwards, on arm64 `_eq_composer_entry` keeps every register.
    let hook = match unsafe { Hook::install(row.caller, compose, &COMPOSER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("chat_bar: hook install failed at {:#x}: {err}", row.caller),
    };
    let relay = replace_direct_call(image, row.site, row.append, append, || {
        APPEND.store(row.append, Ordering::Release);
        Ok(())
    });
    if let Err(err) = relay {
        // SAFETY: the hook was installed above and nothing else patched its entry.
        if !unsafe { hook.remove() } {
            return format!("chat_bar: {err}, composer hook left at {:#x}", row.caller - image.base);
        }
        return format!("chat_bar: {err}");
    }
    std::mem::forget(hook);
    sync_menu();
    format!(
        "chat_bar: native composer action row at {:#x}, render at {:#x}",
        row.site - image.base,
        row.render - image.base
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_composer_action_row() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let row = super::action_row(&image).expect("composer action row");
            let mut pins = Pins::open(&image, "chat_bar");
            pins.address("entry", row.render);
            pins.address("caller", row.caller);
            pins.address("action_row", row.site);
            pins.address("append", row.append);
        }
    }
}
