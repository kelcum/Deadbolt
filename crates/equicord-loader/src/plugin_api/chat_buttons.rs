//! Plugin buttons in the composer. On Windows x64, buttons join the native action row.

use core::ffi::c_void;
use std::collections::{BTreeSet, HashSet};
use std::sync::Mutex;
#[cfg(all(windows, target_arch = "x86_64"))]
use std::sync::OnceLock;
#[cfg(not(all(windows, target_arch = "x86_64")))]
use std::sync::atomic::AtomicUsize;
#[cfg(all(not(windows), target_arch = "x86_64"))]
use std::sync::atomic::Ordering;

use serde_json::json;

use crate::components::gpui::{self, Div, Gpui};
use crate::plugin_api::extensions::ExtensionEntry;
use crate::utils::arguments;
use crate::utils::image::Image;

#[cfg(all(windows, target_arch = "x86_64"))]
type Append = unsafe extern "C-unwind" fn(*mut Div, *mut Div, *mut [usize; 3]) -> *mut Div;
#[cfg(all(windows, target_arch = "x86_64"))]
static APPEND: OnceLock<Append> = OnceLock::new();

#[cfg(not(all(windows, target_arch = "x86_64")))]
static COMPOSER_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
const ARGUMENTS: usize = 6;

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

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
fn locate_composer_render(image: &Image) -> Result<usize, String> {
    let gif = functions_referencing(image, b"GIF_BUTTON_LABEL");
    let gift = functions_referencing(image, b"gift-button");
    let send = functions_referencing(image, b"composer-send-fg");

    let mut hits: Vec<usize> = gif.intersection(&gift).copied().filter(|f| send.contains(f)).collect();
    if hits.is_empty() {
        // Newer Canary builds outline the GIF/gift buttons into child helpers; fall back
        // to the remaining composer-only strings (`composer-send-fg` ∩ `REPLYING_TO_A11Y_LABEL`).
        let replying = functions_referencing(image, b"REPLYING_TO_A11Y_LABEL");
        hits = send.intersection(&replying).copied().collect();
    }
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "ComposerPane::render not unique ({} matches; gif={}, gift={}, send={})",
            hits.len(),
            gif.len(),
            gift.len(),
            send.len()
        )),
    }
}

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
fn entry(image: &Image) -> Result<usize, String> {
    let render = locate_composer_render(image)?;
    if image.arm64 {
        return Ok(render);
    }
    arguments::forwards(image, render, ARGUMENTS).map_err(|refusal| refusal.describe("ComposerPane::render"))?;
    Ok(render)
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

#[cfg(not(all(windows, target_arch = "x86_64")))]
extern "C" fn eq_chat_bar_post(out: *mut [u64; 4]) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` is the initialized 32-byte `AnyElement` written by `ComposerPane::render`.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let entries = crate::plugin_api::extensions::visible_for_slot("chat_button");
    if entries.is_empty() {
        return;
    }

    let g = Gpui;
    let outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<2>(style.layout.gap, 2.0);
    });
    let outer = g.push_any(outer, orig);

    let strip = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.put(style.layout.flex_wrap, 1u8);
        style.px::<2>(style.layout.gap, 2.0);
        style.px::<1>(style.layout.padding + 8, 16.0); // right
        style.px::<1>(style.layout.padding + 24, 16.0); // left
        style.px::<1>(style.layout.padding + 16, 2.0); // bottom
        style.put(style.layout.align_items, 4u8); // Center
        style.put(style.layout.justify_content, 3u8); // FlexEnd (right-aligned, clear of typing indicator)
    });
    let strip = add_buttons(&g, strip, &entries);

    let outer = g.child(outer, strip);
    // SAFETY: `orig` was moved into `outer`, and `into_any` writes the replacement `AnyElement` into `out`.
    g.into_any(outer, out.cast());
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_chat_bar_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_chat_bar_entry",
    ".p2align 2",
    "_eq_chat_bar_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    str x19, [sp, #16]",
    "    mov x19, x8",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    bl {post}",
    "    ldr x19, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    tramp = sym COMPOSER_TRAMP,
    post = sym eq_chat_bar_post,
);

#[cfg(all(not(windows), target_arch = "x86_64"))]
type Render = extern "C-unwind" fn(*mut [u64; 4], usize, usize, usize, usize, usize) -> *mut [u64; 4];

#[cfg(all(not(windows), target_arch = "x86_64"))]
extern "C-unwind" fn detour(out: *mut [u64; 4], a: usize, b: usize, c: usize, d: usize, e: usize) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original: Render = unsafe { std::mem::transmute(COMPOSER_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, c, d, e);
    eq_chat_bar_post(out);
    out
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match entry(image) {
        Ok(t) => t,
        Err(err) => return format!("chat_bar: {err}"),
    };
    #[cfg(target_arch = "aarch64")]
    let detour = eq_chat_bar_entry as *const () as usize;
    #[cfg(all(not(windows), target_arch = "x86_64"))]
    let detour = detour as *const () as usize;
    // SAFETY: `target` is Phoenix's `ComposerPane::render`. On arm64 `_eq_chat_bar_entry` forwards `x0..x4`
    // and `x8` unchanged. On x86-64 the render writes its `AnyElement` to its sret, and the detour forwards
    // the six arguments it reads.
    let hook = match unsafe { Hook::install(target, detour, &COMPOSER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("chat_bar: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!("chat_bar: hooked ComposerPane::render at {:#x}", target - image.base)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn action_row(image: &Image) -> Result<(usize, usize, usize), String> {
    use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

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
    let decode = |start, end| {
        image.read(start, end - start).map(|bytes| {
            Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
                .into_iter()
                .collect::<Vec<_>>()
        })
    };
    let code = decode(render, end).ok_or("composer code unavailable")?;
    let stack = |ins: &Instruction| ins.memory_base() == Register::RBP && ins.memory_index() == Register::None;
    let mut candidates = code.iter().enumerate().filter_map(|(index, call)| {
        let site = call.ip() as usize;
        if !(field..area).contains(&site) || call.code() != Code::Call_rel32_64 {
            return None;
        }
        // Move the stock action list's Vec<AnyElement> header into the append's third argument.
        let [len, address, save_len, header, save_header] = code.get(index.checked_sub(9)?..index - 4)? else {
            return None;
        };
        if len.code() != Code::Mov_r64_rm64
            || !stack(len)
            || address.mnemonic() != Mnemonic::Lea
            || address.op0_register() != Register::R8
            || !stack(address)
            || save_len.code() != Code::Mov_rm64_r64
            || save_len.memory_base() != Register::R8
            || save_len.memory_displacement64() != 16
            || save_len.op1_register() != len.op0_register()
            || header.code() != Code::Movups_xmm_xmmm128
            || !stack(header)
            || header.memory_displacement64().wrapping_add(16) != len.memory_displacement64()
            || save_header.code() != Code::Movaps_xmmm128_xmm
            || save_header.memory_base() != Register::R8
            || save_header.memory_displacement64() != 0
            || save_header.op1_register() != header.op0_register()
        {
            return None;
        }
        let vector = header.memory_displacement64();
        // The renderer populates this same vector with 32-byte erased children after the send control.
        let seeded = code.iter().enumerate().any(|(i, load)| {
            let at = load.ip() as usize;
            (send..field).contains(&at)
                && load.code() == Code::Mov_r64_rm64
                && stack(load)
                && load.memory_displacement64() == vector.wrapping_add(8)
                && code[i + 1..].iter().take(5).any(|stride| {
                    stride.mnemonic() == Mnemonic::Shl
                        && stride.op1_kind() == OpKind::Immediate8
                        && stride.immediate8() == 5
                })
        });
        if !seeded {
            return None;
        }
        let target = call.near_branch_target() as usize;
        let (start, end) = image.function_bounds(target)?;
        if start != target {
            return None;
        }
        let body = decode(start, end)?;
        // Native append walks the vector in AnyElement strides and moves a full Div to the output.
        let consumes_vec = body.windows(4).any(|ops| {
            let [capacity, pointer, len, stride] = ops else {
                return false;
            };
            [capacity, pointer, len].iter().zip([0, 8, 16]).all(|(load, offset)| {
                load.code() == Code::Mov_r64_rm64
                    && load.memory_base() == Register::R8
                    && load.memory_displacement64() == offset
            }) && stride.mnemonic() == Mnemonic::Shl
                && stride.op0_register() == len.op0_register()
                && stride.op1_kind() == OpKind::Immediate8
                && stride.immediate8() == 5
        });
        let returns_div = body.iter().any(|ins| {
            ins.code() == Code::Mov_r32_imm32
                && ins.op0_register() == Register::R8D
                && ins.immediate32() as usize == size_of::<Div>()
        });
        (consumes_vec && returns_div).then_some((site, target))
    });
    let (site, target) = candidates
        .next()
        .filter(|_| candidates.next().is_none())
        .ok_or("native composer action list append unavailable or ambiguous")?;
    arguments::forwards(image, target, 3).map_err(|err| err.describe("composer action list append"))?;
    Ok((render, site, target))
}

#[cfg(all(windows, target_arch = "x86_64"))]
unsafe extern "C-unwind" fn append(out: *mut Div, parent: *mut Div, child: *mut [usize; 3]) -> *mut Div {
    let original = APPEND.get().expect("native action row installed before use");
    // SAFETY: these operands and the result belong to the original native append.
    let result = unsafe { original(out, parent, child) };
    if gpui::is_ready() && result == out {
        let entries = crate::plugin_api::extensions::visible_for_slot("chat_button");
        if !entries.is_empty() {
            // SAFETY: the append initialized out. Move its Div through the native builders and write it back.
            let row = unsafe { out.read() };
            unsafe { out.write(add_buttons(&Gpui, row, &entries)) };
        }
    }
    result
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub fn install(image: &Image) -> String {
    let result = (|| {
        let (_, site, target) = action_row(image)?;
        crate::utils::hook::replace_direct_call(image, site, target, append as *const () as usize, || {
            // SAFETY: action_row validated the operand layout and three-argument Win64 ABI.
            APPEND
                .set(unsafe { std::mem::transmute::<usize, Append>(target) })
                .map_err(|_| "action row already installed")
        })?;
        Ok::<_, String>(site)
    })();
    match result {
        Ok(site) => format!("chat_bar: native composer action row at {:#x}", site - image.base),
        Err(error) => format!("chat_bar: {error}"),
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn locates_native_composer_action_row() {
    use crate::utils::{image::testing::load, pins::Pins};
    let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
        return;
    };
    let mut pins = Pins::open(&image, "chat_bar");
    let (render, site, _) = action_row(&image).expect("native composer action row");
    pins.address("entry", render);
    pins.address("action_row", site);
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_composer_render_hook() {
        for variable in ["EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::entry(&image).ok().map(|at| Address(at - image.base));
            Pins::open(&image, "chat_bar").pin("entry", found);
        }
    }
}
