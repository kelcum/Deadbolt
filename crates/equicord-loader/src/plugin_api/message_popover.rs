//! Live native Message Context capture & `MessageHoverBar` patch hook.
//!
//! Hooks Phoenix's per-message action menu anchor (`"message-menu"` ∩ `"Message Actions"`)
//! strictly to capture live Discord snowflakes (`guild_id`, `channel_id`, `message_id`) for
//! context menus — it MUST NOT inject visible buttons here because Phoenix renders this
//! zero-size anchor on the far left under every single message row (hovered or not).
//! Visible `equicord.ui.messagePopover` buttons are rendered exclusively on the single
//! hovered message row inside `crate::plugin_api::message_decorations`.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;

use iced_x86::{Decoder, DecoderOptions, Mnemonic};

use crate::components::gpui::branch_target;
use crate::utils::arguments;
use crate::utils::image::Image;

static POPOVER_TRAMP: AtomicUsize = AtomicUsize::new(0);
static HOVER_BAR_TRAMP: AtomicUsize = AtomicUsize::new(0);

const ARGUMENTS: usize = 7;

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Locate Phoenix's real floating chat `MessageHoverBar::render` by finding the unique
/// `"hover-bar"` ∩ `"MESSAGE_UTILITIES_A11Y_LABEL"` shell builder and picking its full-bar
/// caller (`>= 0x180` bytes).
pub fn locate_hover_bar_render(image: &Image) -> Result<usize, String> {
    let hb = functions_referencing(image, b"hover-bar");
    let a11y = functions_referencing(image, b"MESSAGE_UTILITIES_A11Y_LABEL");
    let shells: Vec<usize> = hb.intersection(&a11y).copied().collect();
    let [shell] = shells[..] else {
        return Err(format!("hover-bar shell not unique ({} matches)", shells.len()));
    };
    let mut callers: Vec<usize> = image
        .callers(shell)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(from, to)| to.saturating_sub(from) >= 0x180)
        .map(|(from, _)| from)
        .collect();
    callers.sort_unstable();
    callers.dedup();
    let mut jumped_to = Vec::new();
    for &from in &callers {
        let Some((_, to)) = image.function_bounds(from) else {
            continue;
        };
        if image.arm64 {
            // The ARM64 render can also tail-jump (`b`) or call (`bl`) into a second bar builder.
            if let Some(code) = image.read(from, to - from) {
                for (i, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
                    let pc = from + i * 4;
                    match crate::utils::arm64::decode(u32::from_le_bytes(*chunk), pc) {
                        crate::utils::arm64::Ins::B(target) | crate::utils::arm64::Ins::Bl(target)
                            if !(from..to).contains(&target) =>
                        {
                            jumped_to.push(target);
                        }
                        _ => {}
                    }
                }
            }
        } else {
            // The x86 render tail-jumps into a second bar builder that calls the shell too.
            let Some(code) = image.read(from, to - from) else {
                continue;
            };
            jumped_to.extend(
                Decoder::with_ip(64, code, from as u64, DecoderOptions::NONE)
                    .into_iter()
                    .filter(|ins| ins.mnemonic() == Mnemonic::Jmp)
                    .filter_map(|ins| branch_target(image, &ins)),
            );
        }
    }
    callers.retain(|at| !jumped_to.contains(at));
    match callers[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "MessageHoverBar::render not unique ({} matches)",
            callers.len()
        )),
    }
}
/// Locate Phoenix's message hover `"..."` popover button builder via `"message-menu"` ∩ `"Message Actions"`.
pub fn locate_message_popover_render(image: &Image) -> Result<usize, String> {
    let menu = functions_referencing(image, b"message-menu");
    let actions = functions_referencing(image, b"Message Actions");
    let hits: Vec<usize> = menu.intersection(&actions).copied().collect();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "message_popover renderer not unique ({} matches; menu={}, actions={})",
            hits.len(),
            menu.len(),
            actions.len()
        )),
    }
}

fn entry(image: &Image) -> Result<usize, String> {
    let target = locate_message_popover_render(image)?;
    if !image.arm64 {
        // Older builds read one argument less.
        arguments::forwards(image, target, ARGUMENTS)
            .or_else(|_| arguments::forwards(image, target, ARGUMENTS - 1))
            .map_err(|refusal| refusal.describe("renderer"))?;
    }
    Ok(target)
}

extern "C" fn eq_message_popover_post(_out: *mut u8, ch_id: u64, msg_id: u64) {
    // Passively capture live Discord snowflakes (channel_id@0x80, message_id@0x88) loaded
    // before Phoenix moves `MessageActionContext` by value. When a specific row is actively
    // hovered in `message_row`, preserve its exact hovered `message_id` instead of
    // overwriting it with whichever row rendered last. Pass `guild_id = 0` so
    // `record_hovered_message` resolves guild cleanly via `state::channel_guild_id(ch_id)`.
    let hovered = crate::plugin_api::message_decorations::hovered_message_id();
    let message_id = if hovered != 0 { hovered } else { msg_id };
    crate::plugin_api::extensions::record_hovered_message(message_id, ch_id, 0);
}

extern "C" fn eq_hover_bar_pre(props: *mut u8) {
    if props.is_null() || (props as usize) < 0x10000 {
        return;
    }
    if !crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.enabled", false) {
        return;
    }
    // SAFETY: `props` is `&HoverBarProps` passed as `x0` (`rcx` or `rdi` on x86) to `MessageHoverBar::render`.
    // Verified field offsets on live binary (`0x103e59558`):
    //   +49 = show_quick_reacts, +52 = show_delete, +68 = can_add_reaction, +69 = can_edit.
    unsafe {
        if crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noQuickReacts", true) {
            *props.add(49) = 0;
        }
        if crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noShiftDelete", true)
            && *props.add(69) != 0
        {
            *props.add(52) = 1;
        }
    }
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_message_popover_entry();
    fn eq_hover_bar_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_message_popover_entry",
    ".p2align 2",
    "_eq_message_popover_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    str x21, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, #0",
    "    mov x21, #0",
    "    cbz x0, 1f",
    "    cmp x0, #0x10000",
    "    b.lo 1f",
    "    ldp x20, x21, [x0, #0x80]",
    "1:",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl {post}",
    "    ldr x21, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    ".globl _eq_hover_bar_entry",
    ".p2align 2",
    "_eq_hover_bar_entry:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    str x8, [sp, #48]",
    "    bl {hb_pre}",
    "    ldr x8, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #64",
    "    adrp x16, {hb_tramp}@PAGE",
    "    ldr x16, [x16, {hb_tramp}@PAGEOFF]",
    "    br x16",
    tramp = sym POPOVER_TRAMP,
    post = sym eq_message_popover_post,
    hb_pre = sym eq_hover_bar_pre,
    hb_tramp = sym HOVER_BAR_TRAMP,
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    fn eq_hover_bar_entry();
}

// The render tail-jumps, which arguments::forwards cannot follow, so this keeps every argument register and the stack.
#[cfg(all(target_arch = "x86_64", windows))]
core::arch::global_asm!(
    ".globl eq_hover_bar_entry",
    ".p2align 4",
    "eq_hover_bar_entry:",
    "    push rcx",
    "    push rdx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x68",
    "    movdqu [rsp + 0x20], xmm0",
    "    movdqu [rsp + 0x30], xmm1",
    "    movdqu [rsp + 0x40], xmm2",
    "    movdqu [rsp + 0x50], xmm3",
    "    call {hb_pre}",
    "    movdqu xmm0, [rsp + 0x20]",
    "    movdqu xmm1, [rsp + 0x30]",
    "    movdqu xmm2, [rsp + 0x40]",
    "    movdqu xmm3, [rsp + 0x50]",
    "    add rsp, 0x68",
    "    pop r9",
    "    pop r8",
    "    pop rdx",
    "    pop rcx",
    "    jmp qword ptr [rip + {hb_tramp}]",
    hb_pre = sym eq_hover_bar_pre,
    hb_tramp = sym HOVER_BAR_TRAMP,
);
#[cfg(all(target_arch = "x86_64", not(windows)))]
core::arch::global_asm!(
    ".globl eq_hover_bar_entry",
    ".p2align 4",
    "eq_hover_bar_entry:",
    "    push rdi",
    "    push rsi",
    "    push rdx",
    "    push rcx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x88",
    "    movdqu [rsp], xmm0",
    "    movdqu [rsp + 0x10], xmm1",
    "    movdqu [rsp + 0x20], xmm2",
    "    movdqu [rsp + 0x30], xmm3",
    "    movdqu [rsp + 0x40], xmm4",
    "    movdqu [rsp + 0x50], xmm5",
    "    movdqu [rsp + 0x60], xmm6",
    "    movdqu [rsp + 0x70], xmm7",
    "    call {hb_pre}",
    "    movdqu xmm0, [rsp]",
    "    movdqu xmm1, [rsp + 0x10]",
    "    movdqu xmm2, [rsp + 0x20]",
    "    movdqu xmm3, [rsp + 0x30]",
    "    movdqu xmm4, [rsp + 0x40]",
    "    movdqu xmm5, [rsp + 0x50]",
    "    movdqu xmm6, [rsp + 0x60]",
    "    movdqu xmm7, [rsp + 0x70]",
    "    add rsp, 0x88",
    "    pop r9",
    "    pop r8",
    "    pop rcx",
    "    pop rdx",
    "    pop rsi",
    "    pop rdi",
    "    jmp qword ptr [rip + {hb_tramp}]",
    hb_pre = sym eq_hover_bar_pre,
    hb_tramp = sym HOVER_BAR_TRAMP,
);

#[cfg(target_arch = "x86_64")]
type Render = extern "C-unwind" fn(*mut u8, *const u8, usize, usize, f32, usize, usize) -> *mut u8;

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn detour(
    out: *mut u8,
    context: *const u8,
    a: usize,
    b: usize,
    c: f32,
    d: usize,
    e: usize,
) -> *mut u8 {
    let (ch_id, msg_id) = if context.is_null() || (context as usize) < 0x10000 {
        (0, 0)
    } else {
        // SAFETY: `context` is the `MessageActionContext` the builder reads, read before the builder moves it.
        unsafe {
            (
                context.add(0x80).cast::<u64>().read_unaligned(),
                context.add(0x88).cast::<u64>().read_unaligned(),
            )
        }
    };
    // SAFETY: set before the entry is patched.
    let original: Render = unsafe { std::mem::transmute(POPOVER_TRAMP.load(Ordering::Acquire)) };
    original(out, context, a, b, c, d, e);
    eq_message_popover_post(out, ch_id, msg_id);
    out
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match entry(image) {
        Ok(t) => t,
        Err(err) => return format!("message_popover: {err}"),
    };
    #[cfg(target_arch = "aarch64")]
    let detour = eq_message_popover_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let detour = detour as *const () as usize;
    // SAFETY: `target` is Phoenix's message hover menu button builder, which writes an `AnyElement` to its sret
    // and takes no stack argument the detour does not forward. Both detours pass every argument through, the
    // float in `v0` or `xmm0` included.
    let hook = match unsafe { Hook::install(target, detour, &POPOVER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("message_popover: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    let mut msg = format!(
        "message_popover: hooked message hover toolbar at {:#x}",
        target - image.base
    );
    if let Ok(hb) = locate_hover_bar_render(image) {
        // SAFETY: `hb` is `MessageHoverBar::render`, and its entry keeps every argument register before it jumps on.
        if let Ok(h) = unsafe { Hook::install(hb, eq_hover_bar_entry as *const () as usize, &HOVER_BAR_TRAMP) } {
            std::mem::forget(h);
            msg.push_str(&format!(" (+ MessageHoverBar at {:#x})", hb - image.base));
        }
    }
    msg
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_message_popover_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "message_popover");
            pins.pin("renderer", super::entry(&image).ok().map(|at| Address(at - image.base)));
            let hover_bar = super::locate_hover_bar_render(&image).ok();
            pins.pin("hover_bar", hover_bar.map(|at| Address(at - image.base)));
        }
    }
}
